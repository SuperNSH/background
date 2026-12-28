use std::{
    collections::{BTreeMap, BTreeSet},
    future::ready,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::{runtime::Handle, sync::Notify, task::JoinHandle, time::Instant};

use crate::{
    backend::{
        Backend, BackendFuture, CancelBy, TaskEvent, TaskHandler, WorkHandler, WorkKind,
        WorkRequest,
    },
    error::{BackgroundError, ErrorKind},
    job::{FETCH_KEY, Job, Jobs, Spec, Store, TASK_PREFIX, WORK_PREFIX, millis},
    options::{
        BackoffPolicy, Constraints, ExistingPeriodicWorkPolicy, ExistingWorkPolicy, FetchConfig,
        ForegroundOptions, NetworkType, Status, TaskConfig, TaskResult, TaskType, WorkInfo,
        WorkState,
    },
    scheduler::FETCH_TASK_ID,
    system::{Check, InProcess, Planned, System},
};

const SHORTEST_PERIOD: Duration = Duration::from_secs(1);
const DEFAULT_FREQUENCY: Duration = Duration::from_secs(15 * 60);
const LONGEST_SLEEP_MS: u64 = 30_000;
const RECHECK_MS: u64 = 60_000;
const HANDLER_WAIT_MS: u64 = 60_000;
const UNHEARD_DELAY_MS: u64 = 15 * 60_000;
const OS_EARLY_MS: u64 = 60_000;
const SETUP_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Limits {
    pub min_fetch_interval: Duration,
}

struct Clock {
    wall: SystemTime,
    monotonic: Instant,
    offset: Mutex<Duration>,
    #[cfg(test)]
    jump: Mutex<Duration>,
}

impl Clock {
    fn new() -> Self {
        Self {
            wall: SystemTime::now(),
            monotonic: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
            #[cfg(test)]
            jump: Mutex::new(Duration::ZERO),
        }
    }

    fn system(&self) -> SystemTime {
        let now = SystemTime::now();
        #[cfg(test)]
        let now = now + *self.jump.lock().unwrap_or_else(PoisonError::into_inner);
        now
    }

    fn now_ms(&self) -> u64 {
        let mut offset = self.offset.lock().unwrap_or_else(PoisonError::into_inner);
        // why: the monotonic clock stops while a device sleeps, so a wall clock far ahead of it wins.
        let mut now = self.wall + self.monotonic.elapsed() + *offset;
        if let Ok(ahead) = self.system().duration_since(now)
            && ahead > Duration::from_secs(5)
        {
            *offset += ahead;
            now += ahead;
        }
        now.duration_since(UNIX_EPOCH).map_or(0, millis)
    }
}

struct Run {
    id: u64,
    key: String,
    generation: u64,
    event: TaskEvent,
    delivered: bool,
    by_worker: bool,
    deadline_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Success,
    Failure,
    Retry,
    TimedOut,
}

#[derive(Default)]
struct State {
    config: Option<FetchConfig>,
    handler: Option<TaskHandler>,
    worker: Option<WorkHandler>,
    on_timeout: Option<TaskHandler>,
    jobs: Jobs,
    runs: Vec<Run>,
    retry_at: BTreeMap<String, u64>,
    left_to_os: BTreeSet<String>,
    os_fired: BTreeSet<String>,
    os_waiting: BTreeMap<String, u64>,
    failed: BTreeSet<String>,
    changed: BTreeSet<String>,
    next_id: u64,
    run_timeout_ms: u64,
    started_ms: u64,
    stay_open: bool,
    terminating: bool,
    ticker: Option<JoinHandle<()>>,
}

impl State {
    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn heard(&self) -> bool {
        self.handler.is_some() || self.worker.is_some()
    }

    fn put(&mut self, key: &str, spec: Spec, due_ms: u64, boot: String) {
        self.forget(key);
        let generation = self.id();
        self.jobs.insert(
            key.to_owned(),
            Job {
                spec,
                state: WorkState::Scheduled,
                due_ms,
                attempts: 0,
                boot,
                queue: Vec::new(),
                held: false,
                generation,
            },
        );
    }

    fn forget(&mut self, key: &str) {
        self.runs.retain(|run| run.key != key);
        self.retry_at.remove(key);
        self.left_to_os.remove(key);
        self.os_fired.remove(key);
        self.changed.insert(key.to_owned());
    }

    fn cancel(&mut self, key: &str) -> bool {
        if !self.jobs.get(key).is_some_and(Job::live) {
            return false;
        }
        self.forget(key);
        self.end(key, WorkState::Cancelled);
        true
    }

    fn end(&mut self, key: &str, state: WorkState) {
        if key.starts_with(WORK_PREFIX) {
            if let Some(job) = self.jobs.get_mut(key) {
                job.state = state;
                job.queue.clear();
            }
        } else {
            self.jobs.remove(key);
        }
        self.changed.insert(key.to_owned());
    }

    fn settle(&mut self, run: &Run, outcome: Outcome, now: u64) {
        if matches!(outcome, Outcome::Failure | Outcome::TimedOut) {
            self.failed.insert(run.key.clone());
        }
        let generation = self.id();
        let Some(job) = self.jobs.get_mut(&run.key) else {
            return;
        };
        if job.generation != run.generation {
            return;
        }
        self.changed.insert(run.key.clone());
        let periodic = job.spec.period_ms.is_some();
        match outcome {
            Outcome::Retry => {
                job.attempts = job.attempts.saturating_add(1);
                job.due_ms = now.saturating_add(job.spec.backoff_after(job.attempts));
                job.state = WorkState::Scheduled;
            }
            _ if periodic => {
                job.attempts = 0;
                job.state = WorkState::Scheduled;
            }
            Outcome::Success => {
                if job.queue.is_empty() {
                    self.end(&run.key, WorkState::Succeeded);
                } else {
                    job.spec = job.queue.remove(0);
                    job.due_ms = now.saturating_add(job.spec.delay_ms);
                    job.attempts = 0;
                    job.state = WorkState::Scheduled;
                    job.generation = generation;
                }
            }
            Outcome::Failure | Outcome::TimedOut => self.end(&run.key, WorkState::Failed),
        }
    }

    fn take_run(&mut self, id: u64) -> Option<Run> {
        let at = self.runs.iter().position(|run| run.id == id)?;
        Some(self.runs.remove(at))
    }

    fn postpone(&mut self, key: &str, now: u64) {
        self.runs.retain(|run| run.key != key);
        if let Some(job) = self.jobs.get_mut(key)
            && job.live()
        {
            job.state = WorkState::Scheduled;
            job.due_ms = now.saturating_add(UNHEARD_DELAY_MS);
            job.held = true;
            self.changed.insert(key.to_owned());
        }
    }

    fn release_held(&mut self, now: u64) {
        for (key, job) in &mut self.jobs {
            if job.held {
                job.held = false;
                job.due_ms = job.due_ms.min(now);
                self.changed.insert(key.clone());
            }
        }
    }

    fn start_due(&mut self, now: u64, system: &dyn System) {
        let mut due: Vec<(u64, u64, String)> = self
            .jobs
            .iter()
            .filter(|(key, job)| {
                job.state == WorkState::Scheduled
                    && now >= job.due_ms.saturating_sub(job.spec.flex_ms)
                    && now >= self.retry_at.get(*key).copied().unwrap_or(0)
            })
            .map(|(key, job)| (job.due_ms, job.generation, key.clone()))
            .collect();
        due.sort();
        for (_, _, key) in due {
            let work = key.starts_with(WORK_PREFIX);
            if !work && self.runs.iter().any(|run| run.key == key && !run.delivered) {
                continue;
            }
            let id = self.id();
            let fired = self.os_fired.remove(&key);
            let Some(job) = self.jobs.get_mut(&key) else {
                continue;
            };
            if !fired {
                match system.check(&job.spec.constraints) {
                    Check::Met => {}
                    Check::Unmet => {
                        let mut again = now.saturating_add(RECHECK_MS);
                        if job.due_ms > now {
                            again = again.min(job.due_ms);
                        }
                        self.retry_at.insert(key, again);
                        continue;
                    }
                    Check::LeaveToOs => {
                        self.left_to_os.insert(key);
                        continue;
                    }
                }
            }
            self.retry_at.remove(&key);
            self.left_to_os.remove(&key);
            job.held = false;
            if let Some(period) = job.spec.period_ms {
                let missed = now.saturating_sub(job.due_ms) / period;
                job.due_ms = job
                    .due_ms
                    .saturating_add(period.saturating_mul(missed.saturating_add(1)));
            }
            if work || job.spec.period_ms.is_none() {
                job.state = WorkState::Running;
            }
            self.changed.insert(key.clone());
            let event = TaskEvent {
                task_id: job.spec.event_id.clone(),
                timed_out: false,
                input: job.spec.input.clone(),
            };
            self.runs.push(Run {
                id,
                generation: job.generation,
                key,
                event,
                delivered: false,
                by_worker: false,
                deadline_ms: 0,
            });
        }
    }

    fn next_wait(&self, now: u64) -> u64 {
        let jobs = self
            .jobs
            .iter()
            .filter(|(key, job)| {
                job.state == WorkState::Scheduled
                    && !self.left_to_os.contains(*key)
                    && !self
                        .runs
                        .iter()
                        .any(|run| run.key == **key && !run.delivered)
            })
            .map(|(key, job)| {
                job.due_ms
                    .saturating_sub(job.spec.flex_ms)
                    .max(self.retry_at.get(key).copied().unwrap_or(0))
            });
        let runs = self
            .runs
            .iter()
            .filter(|run| run.delivered)
            .map(|run| run.deadline_ms);
        jobs.chain(runs)
            .map(|at| at.saturating_sub(now))
            .min()
            .unwrap_or(LONGEST_SLEEP_MS)
            .clamp(10, LONGEST_SLEEP_MS)
    }

    fn plan(&self) -> Vec<Planned> {
        self.jobs
            .iter()
            .filter(|(_, job)| job.live())
            .map(|(key, job)| {
                let deadline = self
                    .runs
                    .iter()
                    .filter(|run| run.key == *key && run.delivered)
                    .map(|run| run.deadline_ms)
                    .min();
                Planned {
                    key: key.clone(),
                    due_ms: deadline.unwrap_or(job.due_ms),
                    flex_ms: job.spec.flex_ms,
                    period_ms: job.spec.period_ms,
                    constraints: job.spec.constraints,
                    persist: job.spec.persist,
                    reboot: job.spec.reboot,
                    headless: job.spec.headless,
                    alarm: job.spec.alarm,
                    health: job.spec.health,
                }
            })
            .collect()
    }
}

pub(crate) struct Inner {
    limits: Limits,
    system: Arc<dyn System>,
    store: Option<Store>,
    own_runtime: bool,
    clock: Clock,
    notify: Arc<Notify>,
    state: Mutex<State>,
    commits: Mutex<()>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
    pub(crate) fn heard(&self) -> bool {
        self.lock().heard()
    }

    fn boot(&self) -> String {
        self.store
            .as_ref()
            .map_or_else(String::new, |store| store.boot().to_owned())
    }

    fn floor(&self, period: Duration) -> u64 {
        millis(
            period
                .max(self.limits.min_fetch_interval)
                .max(SHORTEST_PERIOD),
        )
    }

    fn wake(self: &Arc<Self>) {
        let mut state = self.lock();
        if state.ticker.as_ref().is_none_or(JoinHandle::is_finished) {
            let current = if self.own_runtime {
                None
            } else {
                Handle::try_current().ok()
            };
            match current.map_or_else(own_runtime, Some) {
                Some(handle) => {
                    state.ticker = Some(handle.spawn(drive(Arc::downgrade(self))));
                }
                None => log::error!("nsh-background: no thread for timers could be started"),
            }
        }
        drop(state);
        self.notify.notify_one();
    }

    fn commit(&self) -> Result<(), BackgroundError> {
        let _order = self.commits.lock().unwrap_or_else(PoisonError::into_inner);
        let (changes, plan) = {
            let mut state = self.lock();
            let changed = std::mem::take(&mut state.changed);
            let changes: Vec<(String, Option<Job>)> = changed
                .into_iter()
                .map(|key| {
                    let job = state.jobs.get(&key).filter(|job| job.spec.persist).cloned();
                    (key, job)
                })
                .collect();
            (changes, state.plan())
        };
        if let Some(store) = &self.store
            && !changes.is_empty()
        {
            store.save(&changes).map_err(|error| {
                log::error!("nsh-background: cannot save the work: {error}");
                BackgroundError::new(ErrorKind::Backend)
            })?;
        }
        self.system.apply(&plan)
    }

    fn commit_logged(&self) {
        if let Err(error) = self.commit() {
            log::error!("nsh-background: the system scheduler was not updated: {error}");
        }
    }

    fn tick(self: &Arc<Self>) {
        let expired = {
            let mut state = self.lock();
            let now = self.clock.now_ms();
            let late: Vec<u64> = state
                .runs
                .iter()
                .filter(|run| run.delivered && run.deadline_ms <= now)
                .map(|run| run.id)
                .collect();
            let mut expired = Vec::new();
            for id in late {
                if let Some(run) = state.take_run(id) {
                    state.settle(&run, Outcome::TimedOut, now);
                    expired.push(run);
                }
            }
            state.start_due(now, self.system.as_ref());
            expired
        };
        for run in expired {
            self.report_timeout(run);
        }
        self.deliver();
        self.complete();
        self.commit_logged();
        self.exit_when_done();
    }

    fn report_timeout(&self, run: Run) {
        let event = TaskEvent {
            timed_out: true,
            ..run.event
        };
        let listener = {
            let state = self.lock();
            if run.by_worker {
                state.on_timeout.clone()
            } else {
                state.handler.clone()
            }
        };
        let Some(listener) = listener else {
            return;
        };
        if catch_unwind(AssertUnwindSafe(|| listener(event))).is_err() {
            log::error!("nsh-background: a task handler panicked");
        }
    }

    fn deliver(&self) {
        loop {
            let next = {
                let mut state = self.lock();
                let now = self.clock.now_ms();
                let timeout = state.run_timeout_ms;
                let handler = state.handler.clone();
                let worker = state.worker.clone();
                state
                    .runs
                    .iter_mut()
                    .find(|run| {
                        !run.delivered
                            && (handler.is_some()
                                || (worker.is_some() && run.key.starts_with(WORK_PREFIX)))
                    })
                    .map(|run| {
                        run.delivered = true;
                        run.deadline_ms = now.saturating_add(timeout);
                        let worker = worker.filter(|_| run.key.starts_with(WORK_PREFIX));
                        run.by_worker = worker.is_some();
                        (run.id, run.event.clone(), handler, worker)
                    })
            };
            let Some((id, event, handler, worker)) = next else {
                return;
            };
            let result = catch_unwind(AssertUnwindSafe(|| match (worker, handler) {
                (Some(worker), _) => worker(event),
                (None, Some(handler)) => {
                    handler(event);
                    TaskResult::Pending
                }
                (None, None) => TaskResult::Pending,
            }))
            .unwrap_or_else(|_| {
                log::error!("nsh-background: a task handler panicked");
                TaskResult::Failure
            });
            self.settle_run(id, result);
        }
    }

    fn settle_run(&self, id: u64, result: TaskResult) {
        let outcome = match result {
            TaskResult::Success => Outcome::Success,
            TaskResult::Failure => Outcome::Failure,
            TaskResult::Retry => Outcome::Retry,
            TaskResult::Pending => return,
        };
        let now = self.clock.now_ms();
        let mut state = self.lock();
        if let Some(run) = state.take_run(id) {
            state.settle(&run, outcome, now);
        }
    }

    fn complete(&self) {
        let done: Vec<(String, bool)> = {
            let mut state = self.lock();
            let now = self.clock.now_ms();
            let unheard: Vec<String> = state
                .os_waiting
                .iter()
                .filter(|(key, until)| {
                    **until <= now
                        && state
                            .runs
                            .iter()
                            .any(|run| run.key == **key && !run.delivered)
                })
                .map(|(key, _)| key.clone())
                .collect();
            for key in &unheard {
                state.postpone(key, now);
                state.failed.insert(key.clone());
            }
            let done: Vec<String> = state
                .os_waiting
                .keys()
                .filter(|key| {
                    !state.os_fired.contains(*key) && !state.runs.iter().any(|run| run.key == **key)
                })
                .cloned()
                .collect();
            done.into_iter()
                .map(|key| {
                    state.os_waiting.remove(&key);
                    let success = !state.failed.remove(&key);
                    (key, success)
                })
                .collect()
        };
        if done.is_empty() {
            return;
        }
        self.commit_logged();
        for (key, success) in done {
            self.system.completed(&key, success);
        }
        self.commit_logged();
    }

    fn exit_when_done(&self) {
        if !self.system.launched_in_background() {
            return;
        }
        {
            let mut state = self.lock();
            if state.stay_open || state.terminating {
                return;
            }
            let now = self.clock.now_ms();
            if now < state.started_ms.saturating_add(SETUP_MS) {
                return;
            }
            let heard = state.heard();
            let unheard = !heard || state.runs.iter().any(|run| !run.delivered);
            if unheard && now < state.started_ms.saturating_add(HANDLER_WAIT_MS) {
                return;
            }
            let waiting: Vec<String> = state
                .jobs
                .iter()
                .filter(|(_, job)| !heard && job.live() && job.due_ms <= now)
                .map(|(key, _)| key.clone())
                .chain(
                    state
                        .runs
                        .iter()
                        .filter(|run| !run.delivered)
                        .map(|run| run.key.clone()),
                )
                .collect();
            for key in waiting {
                state.postpone(&key, now);
            }
            if heard {
                let soon = now.saturating_add(SETUP_MS);
                let busy = !state.runs.is_empty()
                    || state.jobs.values().any(|job| {
                        job.state == WorkState::Scheduled
                            && job.due_ms.saturating_sub(job.spec.flex_ms) <= soon
                    });
                if busy {
                    return;
                }
            }
            state.terminating = true;
        }
        self.commit_logged();
        self.system.terminate();
    }

    #[cfg_attr(
        not(any(target_os = "android", target_os = "ios", test)),
        allow(dead_code)
    )]
    pub(crate) fn os_wake(
        self: &Arc<Self>,
        matches: impl Fn(&str, &Job) -> bool,
        key: Option<&str>,
        woke: impl FnOnce(Vec<String>),
    ) {
        {
            let now = self.clock.now_ms();
            let mut state = self.lock();
            let heard = state.heard();
            let woken: Vec<(String, bool)> = state
                .jobs
                .iter()
                .filter(|(key, job)| {
                    job.state == WorkState::Scheduled
                        && matches(key, job)
                        && job.due_ms.saturating_sub(job.spec.flex_ms)
                            <= now.saturating_add(OS_EARLY_MS)
                })
                .map(|(key, job)| (key.clone(), job.spec.headless))
                .collect();
            let needs_app = !heard && woken.iter().any(|(_, headless)| *headless);
            let mut fired = Vec::new();
            for (key, headless) in woken {
                if !heard && !headless {
                    state.postpone(&key, now);
                    continue;
                }
                if let Some(job) = state.jobs.get_mut(&key) {
                    job.due_ms = job.due_ms.min(now);
                }
                state.retry_at.remove(&key);
                state.left_to_os.remove(&key);
                state.os_fired.insert(key.clone());
                let until = now.saturating_add(HANDLER_WAIT_MS);
                state.os_waiting.insert(key.clone(), until);
                fired.push(key);
            }
            let started: Vec<String> = state
                .runs
                .iter()
                .map(|run| run.key.clone())
                .filter(|key| {
                    !fired.contains(key) && state.jobs.get(key).is_some_and(|job| matches(key, job))
                })
                .collect();
            for key in started {
                state
                    .os_waiting
                    .insert(key.clone(), now.saturating_add(HANDLER_WAIT_MS));
                fired.push(key);
            }
            if let Some(key) = key {
                let until = if needs_app {
                    now.saturating_add(HANDLER_WAIT_MS)
                } else {
                    now
                };
                state.os_waiting.entry(key.to_owned()).or_insert(until);
            }
            woke(fired);
        }
        self.wake();
    }

    #[cfg_attr(
        not(any(target_os = "android", target_os = "ios", test)),
        allow(dead_code)
    )]
    pub(crate) fn os_expired(self: &Arc<Self>, matches: impl Fn(&str) -> bool) {
        let expired = {
            let now = self.clock.now_ms();
            let mut state = self.lock();
            let ids: Vec<u64> = state
                .runs
                .iter()
                .filter(|run| matches(&run.key))
                .map(|run| run.id)
                .collect();
            let mut expired = Vec::new();
            for id in ids {
                if let Some(run) = state.take_run(id) {
                    state.settle(&run, Outcome::Retry, now);
                    if run.delivered {
                        expired.push(run);
                    }
                }
            }
            state.os_waiting.retain(|key, _| !matches(key));
            expired
        };
        for run in expired {
            self.report_timeout(run);
        }
        self.commit_logged();
        self.wake();
    }
}

async fn drive(inner: Weak<Inner>) {
    loop {
        let Some(strong) = inner.upgrade() else {
            return;
        };
        strong.tick();
        let notify = strong.notify.clone();
        let wait = {
            let now = strong.clock.now_ms();
            Duration::from_millis(strong.lock().next_wait(now))
        };
        drop(strong);
        let _ = tokio::time::timeout(wait, notify.notified()).await;
    }
}

fn own_runtime() -> Option<Handle> {
    static OWN: OnceLock<Option<Handle>> = OnceLock::new();
    OWN.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .ok()?;
        let handle = runtime.handle().clone();
        std::thread::Builder::new()
            .name("nsh-background".to_owned())
            .spawn(move || runtime.block_on(std::future::pending::<()>()))
            .ok()?;
        Some(handle)
    })
    .clone()
}

pub struct LocalBackend {
    pub(crate) inner: Arc<Inner>,
}

impl LocalBackend {
    pub fn new(limits: Limits) -> Self {
        Self::build(limits, Arc::new(InProcess), None, false)
    }

    #[must_use]
    pub fn with_run_timeout(self, timeout: Duration) -> Self {
        self.inner.lock().run_timeout_ms = millis(timeout).max(1);
        self
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn on_system(limits: Limits, system: Arc<dyn System>, store: Option<Store>) -> Self {
        Self::build(limits, system, store, true)
    }

    fn build(
        limits: Limits,
        system: Arc<dyn System>,
        store: Option<Store>,
        own_runtime: bool,
    ) -> Self {
        let clock = Clock::new();
        let mut state = State {
            run_timeout_ms: millis(system.run_timeout()),
            started_ms: clock.now_ms(),
            jobs: store.as_ref().map(Store::load).unwrap_or_default(),
            ..State::default()
        };
        let keys: Vec<String> = state.jobs.keys().cloned().collect();
        for key in keys {
            let generation = state.id();
            if let Some(job) = state.jobs.get_mut(&key) {
                job.generation = generation;
            }
        }
        let resumed = !state.jobs.is_empty();
        let inner = Arc::new(Inner {
            limits,
            system,
            store,
            own_runtime,
            clock,
            notify: Arc::new(Notify::new()),
            state: Mutex::new(state),
            commits: Mutex::new(()),
        });
        if own_runtime {
            inner.commit_logged();
            if resumed || inner.system.launched_in_background() {
                inner.wake();
            }
        }
        Self { inner }
    }

    fn insert(&self, key: String, spec: Spec, delay_ms: u64) -> Result<(), BackgroundError> {
        if spec.persist {
            self.inner.system.persistence()?;
        }
        let due = self.inner.clock.now_ms().saturating_add(delay_ms);
        let boot = self.inner.boot();
        let before = {
            let mut state = self.inner.lock();
            let before = state.jobs.get(&key).cloned();
            state.put(&key, spec, due, boot);
            before
        };
        self.apply_change(&key, before)
    }

    fn apply_change(&self, key: &str, before: Option<Job>) -> Result<(), BackgroundError> {
        if let Err(error) = self.inner.commit() {
            {
                let mut state = self.inner.lock();
                state.forget(key);
                match before {
                    Some(job) => state.jobs.insert(key.to_owned(), job),
                    None => state.jobs.remove(key),
                };
            }
            self.inner.commit_logged();
            return Err(error);
        }
        self.inner.wake();
        Ok(())
    }

    fn finish_run(&self, task_id: &str, result: TaskResult) -> Result<(), BackgroundError> {
        let run = {
            let state = self.inner.lock();
            state
                .runs
                .iter()
                .find(|run| run.delivered && run.event.task_id == task_id)
                .map(|run| run.id)
        };
        let Some(id) = run else {
            return Ok(());
        };
        self.inner.settle_run(id, result);
        self.inner.complete();
        let saved = self.inner.commit();
        self.inner.wake();
        saved
    }

    fn register_now(&self, request: WorkRequest) -> Result<(), BackgroundError> {
        let WorkRequest {
            kind,
            unique_name,
            task_name,
            input,
            initial_delay,
            frequency,
            flex_interval,
            constraints,
            existing_work_policy,
            existing_periodic_work_policy,
            backoff_policy,
            backoff_policy_delay,
            tag,
            stop_on_terminate,
            start_on_boot,
        } = request;
        let persist = stop_on_terminate == Some(false);
        let delay_ms = initial_delay.map_or(0, millis);
        let period_ms = match kind {
            WorkKind::OneOff => None,
            WorkKind::Periodic => Some(self.inner.floor(frequency.unwrap_or(DEFAULT_FREQUENCY))),
        };
        let spec = Spec {
            event_id: task_name,
            period_ms,
            delay_ms,
            flex_ms: period_ms
                .zip(flex_interval)
                .map_or(0, |(period, flex)| millis(flex).min(period)),
            input,
            tags: tag.into_iter().collect(),
            constraints: constraints.unwrap_or_default(),
            backoff_ms: backoff_policy_delay.map_or(0, millis),
            linear_backoff: backoff_policy == Some(BackoffPolicy::Linear),
            health: false,
            alarm: false,
            persist,
            reboot: persist && start_on_boot == Some(true),
            headless: persist,
        };
        let policy = match kind {
            WorkKind::OneOff => existing_work_policy.unwrap_or(ExistingWorkPolicy::Keep),
            WorkKind::Periodic => match existing_periodic_work_policy {
                None | Some(ExistingPeriodicWorkPolicy::Keep) => ExistingWorkPolicy::Keep,
                Some(ExistingPeriodicWorkPolicy::Replace) => ExistingWorkPolicy::Replace,
                Some(ExistingPeriodicWorkPolicy::Update) => ExistingWorkPolicy::Update,
            },
        };
        let key = format!("{WORK_PREFIX}{unique_name}");
        let live = self.inner.lock().jobs.get(&key).is_some_and(Job::live);
        if !live || policy == ExistingWorkPolicy::Replace {
            return self.insert(key, spec, delay_ms);
        }
        if policy == ExistingWorkPolicy::Keep {
            return Ok(());
        }
        if spec.persist {
            self.inner.system.persistence()?;
        }
        let before = {
            let mut state = self.inner.lock();
            let before = state.jobs.get(&key).cloned();
            if let Some(job) = state.jobs.get_mut(&key) {
                if policy == ExistingWorkPolicy::Append {
                    job.queue.push(spec);
                } else {
                    job.spec = spec;
                }
            }
            state.retry_at.remove(&key);
            state.left_to_os.remove(&key);
            state.changed.insert(key.clone());
            before
        };
        self.apply_change(&key, before)
    }

    fn stop_now(&self, task_id: Option<&str>) -> Result<bool, BackgroundError> {
        let stopped = {
            let mut state = self.inner.lock();
            let keys: Vec<String> = match task_id {
                None => state.jobs.keys().cloned().collect(),
                Some(FETCH_TASK_ID) => vec![FETCH_KEY.to_owned()],
                Some(task_id) => vec![format!("{TASK_PREFIX}{task_id}")],
            };
            let mut stopped = false;
            for key in keys {
                stopped |= state.cancel(&key);
            }
            stopped
        };
        self.inner.complete();
        self.inner.commit()?;
        Ok(stopped)
    }
}

impl Drop for LocalBackend {
    fn drop(&mut self) {
        if let Some(ticker) = self.inner.lock().ticker.take() {
            ticker.abort();
        }
    }
}

fn fetch_constraints(config: &FetchConfig) -> Constraints {
    Constraints {
        requires_battery_not_low: config.requires_battery_not_low,
        requires_charging: config.requires_charging,
        requires_device_idle: config.requires_device_idle,
        requires_storage_not_low: config.requires_storage_not_low,
        required_network_type: (config.required_network_type != NetworkType::None)
            .then_some(config.required_network_type),
    }
}

fn task_constraints(config: &TaskConfig) -> Constraints {
    let network = match config.required_network_type {
        NetworkType::None if config.requires_network_connectivity => Some(NetworkType::Any),
        NetworkType::None => None,
        kind => Some(kind),
    };
    Constraints {
        requires_battery_not_low: config.requires_battery_not_low,
        requires_charging: config.requires_charging,
        requires_device_idle: config.requires_device_idle,
        requires_storage_not_low: config.requires_storage_not_low,
        required_network_type: network,
    }
}

impl Backend for LocalBackend {
    fn status(&self) -> BackendFuture<'_, Result<Status, BackgroundError>> {
        Box::pin(ready(Ok(self.inner.system.status())))
    }

    fn configure(
        &self,
        config: FetchConfig,
        handler: TaskHandler,
    ) -> BackendFuture<'_, Result<Status, BackgroundError>> {
        {
            let mut state = self.inner.lock();
            let mut config = config;
            config.minimum_fetch_interval = config
                .minimum_fetch_interval
                .max(self.inner.limits.min_fetch_interval);
            state.config = Some(config);
            state.handler = Some(handler);
            let now = self.inner.clock.now_ms();
            state.release_held(now);
        }
        self.inner.deliver();
        self.inner.complete();
        self.inner.commit_logged();
        self.inner.wake();
        Box::pin(ready(Ok(self.inner.system.status())))
    }

    fn execute(
        &self,
        handler: WorkHandler,
        on_timeout: Option<TaskHandler>,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        {
            let mut state = self.inner.lock();
            state.worker = Some(handler);
            state.on_timeout = on_timeout;
            let now = self.inner.clock.now_ms();
            state.release_held(now);
        }
        self.inner.deliver();
        self.inner.complete();
        self.inner.commit_logged();
        self.inner.wake();
        Box::pin(ready(Ok(())))
    }

    fn start(&self) -> BackendFuture<'_, Result<Status, BackgroundError>> {
        let config = self.inner.lock().config;
        let started = config
            .ok_or_else(|| BackgroundError::new(ErrorKind::NotConfigured))
            .and_then(|config| {
                let period = self.inner.floor(config.minimum_fetch_interval);
                let persist = !config.stop_on_terminate;
                let spec = Spec {
                    event_id: FETCH_TASK_ID.to_owned(),
                    period_ms: Some(period),
                    delay_ms: period,
                    constraints: fetch_constraints(&config),
                    alarm: config.force_alarm_manager,
                    persist,
                    reboot: persist && config.start_on_boot,
                    headless: persist && config.enable_headless,
                    ..Spec::default()
                };
                self.insert(FETCH_KEY.to_owned(), spec, period)?;
                Ok(self.inner.system.status())
            });
        Box::pin(ready(started))
    }

    fn stop(&self, task_id: Option<&str>) -> BackendFuture<'_, Result<bool, BackgroundError>> {
        Box::pin(ready(self.stop_now(task_id)))
    }

    fn schedule_task(
        &self,
        config: TaskConfig,
    ) -> BackendFuture<'_, Result<bool, BackgroundError>> {
        let period = config.periodic.then(|| self.inner.floor(config.delay));
        let delay = period.unwrap_or_else(|| millis(config.delay));
        let persist = !config.stop_on_terminate;
        let spec = Spec {
            event_id: config.task_id.clone(),
            period_ms: period,
            delay_ms: delay,
            constraints: task_constraints(&config),
            health: config.task_type == TaskType::HealthResearch,
            alarm: config.force_alarm_manager,
            persist,
            reboot: persist && config.start_on_boot,
            headless: persist && config.enable_headless,
            ..Spec::default()
        };
        let key = format!("{TASK_PREFIX}{}", config.task_id);
        Box::pin(ready(self.insert(key, spec, delay).map(|()| true)))
    }

    fn finish(&self, task_id: &str) -> BackendFuture<'_, Result<(), BackgroundError>> {
        Box::pin(ready(self.finish_run(task_id, TaskResult::Success)))
    }

    fn finish_with_result(
        &self,
        task_id: &str,
        result: TaskResult,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        Box::pin(ready(self.finish_run(task_id, result)))
    }

    fn register(&self, request: WorkRequest) -> BackendFuture<'_, Result<(), BackgroundError>> {
        Box::pin(ready(self.register_now(request)))
    }

    fn is_scheduled(&self, unique_name: &str) -> BackendFuture<'_, Result<bool, BackgroundError>> {
        let key = format!("{WORK_PREFIX}{unique_name}");
        let live = self.inner.lock().jobs.get(&key).is_some_and(Job::live);
        Box::pin(ready(Ok(live)))
    }

    fn work_info(
        &self,
        unique_name: &str,
    ) -> BackendFuture<'_, Result<Option<WorkInfo>, BackgroundError>> {
        let key = format!("{WORK_PREFIX}{unique_name}");
        let info = self.inner.lock().jobs.get(&key).map(|job| WorkInfo {
            unique_name: unique_name.to_owned(),
            state: job.state,
            is_periodic: job.spec.period_ms.is_some(),
            task_name: Some(job.spec.event_id.clone()),
            tags: job.spec.tags.clone(),
        });
        Box::pin(ready(Ok(info)))
    }

    fn cancel(&self, cancel_by: CancelBy) -> BackendFuture<'_, Result<(), BackgroundError>> {
        {
            let mut state = self.inner.lock();
            let keys: Vec<String> = match cancel_by {
                CancelBy::UniqueName(name) => vec![format!("{WORK_PREFIX}{name}")],
                CancelBy::Tag(tag) => state
                    .jobs
                    .iter()
                    .filter(|(key, job)| {
                        key.starts_with(WORK_PREFIX)
                            && std::iter::once(&job.spec)
                                .chain(&job.queue)
                                .any(|spec| spec.tags.contains(&tag))
                    })
                    .map(|(key, _)| key.clone())
                    .collect(),
                CancelBy::All => state
                    .jobs
                    .keys()
                    .filter(|key| key.starts_with(WORK_PREFIX))
                    .cloned()
                    .collect(),
            };
            for key in keys {
                state.cancel(&key);
            }
        }
        self.inner.complete();
        Box::pin(ready(self.inner.commit()))
    }

    fn start_foreground(
        &self,
        options: ForegroundOptions,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        Box::pin(ready(self.inner.system.start_foreground(&options)))
    }

    fn stop_foreground(&self) -> BackendFuture<'_, Result<(), BackgroundError>> {
        Box::pin(ready(self.inner.system.stop_foreground()))
    }

    fn remove_persistent(&self) -> BackendFuture<'_, Result<(), BackgroundError>> {
        {
            let mut state = self.inner.lock();
            let persisted: Vec<String> = state
                .jobs
                .iter()
                .filter(|(_, job)| job.spec.persist)
                .map(|(key, _)| key.clone())
                .collect();
            for key in persisted {
                state.cancel(&key);
                state.jobs.remove(&key);
            }
            state.changed.clear();
        }
        self.inner.complete();
        let removed = self
            .inner
            .store
            .as_ref()
            .map_or(Ok(()), Store::delete)
            .map_err(|error| {
                log::error!("nsh-background: cannot delete the saved work: {error}");
                BackgroundError::new(ErrorKind::Backend)
            })
            .and_then(|()| self.inner.system.remove_all())
            .and_then(|()| self.inner.commit());
        Box::pin(ready(removed))
    }

    fn launched_in_background(&self) -> bool {
        self.inner.system.launched_in_background()
    }

    fn stay_open(&self) {
        self.inner.lock().stay_open = true;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    use super::*;
    use crate::options::Input;

    const SECOND: Duration = Duration::from_secs(1);
    const MINUTE: Duration = Duration::from_secs(60);

    #[derive(Default)]
    struct Scripted {
        check: Mutex<Option<Check>>,
        refuse_apply: AtomicBool,
        plans: Mutex<Vec<Vec<Planned>>>,
        completed: Mutex<Vec<(String, bool)>>,
        removed: AtomicBool,
    }

    impl Scripted {
        fn answer(&self, check: Check) {
            *self.check.lock().unwrap() = Some(check);
        }
    }

    impl System for Scripted {
        fn check(&self, constraints: &Constraints) -> Check {
            if *constraints == Constraints::default() {
                Check::Met
            } else {
                self.check.lock().unwrap().unwrap_or(Check::Met)
            }
        }

        fn persistence(&self) -> Result<(), BackgroundError> {
            Ok(())
        }

        fn apply(&self, plan: &[Planned]) -> Result<(), BackgroundError> {
            if self.refuse_apply.load(Ordering::SeqCst) && !plan.is_empty() {
                return Err(BackgroundError::new(ErrorKind::Backend));
            }
            self.plans.lock().unwrap().push(plan.to_vec());
            Ok(())
        }

        fn remove_all(&self) -> Result<(), BackgroundError> {
            self.removed.store(true, Ordering::SeqCst);
            Ok(())
        }

        fn completed(&self, key: &str, success: bool) {
            self.completed
                .lock()
                .unwrap()
                .push((key.to_owned(), success));
        }
    }

    type Events = Arc<Mutex<Vec<TaskEvent>>>;

    fn backend(system: &Arc<Scripted>, store: Option<Store>) -> LocalBackend {
        let system: Arc<dyn System> = system.clone();
        LocalBackend::build(Limits::default(), system, store, false)
    }

    async fn worker(backend: &LocalBackend, result: TaskResult) -> Events {
        let events = Events::default();
        let sink = events.clone();
        backend
            .execute(
                Arc::new(move |event: TaskEvent| {
                    sink.lock().unwrap().push(event);
                    result
                }),
                None,
            )
            .await
            .unwrap();
        events
    }

    async fn watched_worker(backend: &LocalBackend) -> (Events, Events) {
        let (events, timeouts) = (Events::default(), Events::default());
        let (ran, late) = (events.clone(), timeouts.clone());
        backend
            .execute(
                Arc::new(move |event: TaskEvent| {
                    ran.lock().unwrap().push(event);
                    TaskResult::Pending
                }),
                Some(Arc::new(move |event: TaskEvent| {
                    late.lock().unwrap().push(event);
                })),
            )
            .await
            .unwrap();
        (events, timeouts)
    }

    fn request(name: &str, delay: Duration) -> WorkRequest {
        WorkRequest {
            kind: WorkKind::OneOff,
            unique_name: name.to_owned(),
            task_name: name.to_owned(),
            input: Input::new(),
            initial_delay: Some(delay),
            frequency: None,
            flex_interval: None,
            constraints: None,
            existing_work_policy: None,
            existing_periodic_work_policy: None,
            backoff_policy: None,
            backoff_policy_delay: None,
            tag: None,
            stop_on_terminate: None,
            start_on_boot: None,
        }
    }

    async fn state(backend: &LocalBackend, name: &str) -> WorkState {
        backend.work_info(name).await.unwrap().unwrap().state
    }

    async fn wait(time: Duration) {
        tokio::time::sleep(time).await;
    }

    fn count(events: &Events) -> usize {
        events.lock().unwrap().len()
    }

    #[test]
    fn work_registered_outside_a_tokio_runtime_still_runs() {
        let backend = LocalBackend::new(Limits::default());
        let (sent, ran) = mpsc::channel();
        let handler: WorkHandler = Arc::new(move |event: TaskEvent| {
            let _ = sent.send(event.task_id);
            TaskResult::Success
        });
        crate::backend::resolve_now(backend.execute(handler, None)).unwrap();
        crate::backend::resolve_now(
            backend.register(request("outside", Duration::from_millis(20))),
        )
        .unwrap();
        assert_eq!(ran.recv_timeout(10 * SECOND).unwrap(), "outside");
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_the_fetch_id_stops_the_fetch() {
        let backend = backend(&Arc::default(), None);
        let (events, handler) = crate::testing::recording();
        backend
            .configure(FetchConfig::default(), handler)
            .await
            .unwrap();
        backend.start().await.unwrap();
        assert_eq!(backend.stop(Some(FETCH_TASK_ID)).await, Ok(true));
        wait(60 * MINUTE).await;
        assert_eq!(count(&events), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_leaves_finished_work_as_it_ended() {
        let backend = backend(&Arc::default(), None);
        worker(&backend, TaskResult::Success).await;
        backend
            .register(request("done", Duration::ZERO))
            .await
            .unwrap();
        backend
            .register(request("later", 60 * MINUTE))
            .await
            .unwrap();
        wait(SECOND).await;
        backend.cancel(CancelBy::All).await.unwrap();
        assert_eq!(state(&backend, "done").await, WorkState::Succeeded);
        assert_eq!(state(&backend, "later").await, WorkState::Cancelled);
    }

    #[tokio::test(start_paused = true)]
    async fn appended_work_runs_after_the_work_it_follows() {
        let backend = backend(&Arc::default(), None);
        let events = worker(&backend, TaskResult::Success).await;
        backend
            .register(request("chain", 2 * MINUTE))
            .await
            .unwrap();
        let next = WorkRequest {
            task_name: "second".to_owned(),
            existing_work_policy: Some(ExistingWorkPolicy::Append),
            ..request("chain", MINUTE)
        };
        backend.register(next).await.unwrap();
        wait(2 * MINUTE + SECOND).await;
        assert_eq!(count(&events), 1);
        assert_eq!(state(&backend, "chain").await, WorkState::Scheduled);
        wait(MINUTE).await;
        let ran: Vec<String> = events
            .lock()
            .unwrap()
            .iter()
            .map(|event| event.task_id.clone())
            .collect();
        assert_eq!(ran, ["chain", "second"]);
        assert_eq!(state(&backend, "chain").await, WorkState::Succeeded);
    }

    #[tokio::test(start_paused = true)]
    async fn an_update_keeps_the_deadline_and_changes_the_work() {
        let backend = backend(&Arc::default(), None);
        let events = worker(&backend, TaskResult::Success).await;
        backend
            .register(request("sync", 10 * MINUTE))
            .await
            .unwrap();
        wait(9 * MINUTE).await;
        let update = WorkRequest {
            task_name: "newer".to_owned(),
            existing_work_policy: Some(ExistingWorkPolicy::Update),
            ..request("sync", 10 * MINUTE)
        };
        backend.register(update).await.unwrap();
        wait(MINUTE + SECOND).await;
        assert_eq!(events.lock().unwrap()[0].task_id, "newer");
    }

    #[tokio::test(start_paused = true)]
    async fn work_is_running_until_finished_and_fails_with_a_timeout_event() {
        let backend = backend(&Arc::default(), None).with_run_timeout(MINUTE);
        let (events, handler) = crate::testing::recording();
        backend
            .configure(FetchConfig::default(), handler)
            .await
            .unwrap();
        backend
            .register(request("slow", Duration::ZERO))
            .await
            .unwrap();
        backend
            .register(request("quick", Duration::ZERO))
            .await
            .unwrap();
        wait(SECOND).await;
        assert_eq!(state(&backend, "slow").await, WorkState::Running);
        backend.finish("quick").await.unwrap();
        assert_eq!(state(&backend, "quick").await, WorkState::Succeeded);
        wait(MINUTE).await;
        assert_eq!(state(&backend, "slow").await, WorkState::Failed);
        let timed_out: Vec<String> = events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.timed_out)
            .map(|event| event.task_id.clone())
            .collect();
        assert_eq!(timed_out, ["slow"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_retry_runs_again_after_its_backoff_and_a_failure_does_not() {
        let backend = backend(&Arc::default(), None);
        let events = worker(&backend, TaskResult::Retry).await;
        let retried = WorkRequest {
            backoff_policy: Some(BackoffPolicy::Linear),
            backoff_policy_delay: Some(20 * SECOND),
            ..request("again", Duration::ZERO)
        };
        backend.register(retried).await.unwrap();
        wait(SECOND).await;
        assert_eq!(count(&events), 1);
        wait(20 * SECOND).await;
        assert_eq!(count(&events), 2);
        wait(30 * SECOND).await;
        assert_eq!(count(&events), 2);
        wait(10 * SECOND).await;
        assert_eq!(count(&events), 3);

        backend.cancel(CancelBy::All).await.unwrap();
        let failed = worker(&backend, TaskResult::Failure).await;
        backend
            .register(request("broken", Duration::ZERO))
            .await
            .unwrap();
        wait(60 * MINUTE).await;
        assert_eq!(count(&failed), 1);
        assert_eq!(state(&backend, "broken").await, WorkState::Failed);
    }

    #[tokio::test(start_paused = true)]
    async fn unmet_constraints_hold_the_work_until_they_are_met() {
        let system = Arc::<Scripted>::default();
        system.answer(Check::Unmet);
        let backend = backend(&system, None);
        let events = worker(&backend, TaskResult::Success).await;
        let charging = WorkRequest {
            constraints: Some(Constraints {
                requires_charging: true,
                ..Constraints::default()
            }),
            ..request("charging", Duration::ZERO)
        };
        backend.register(charging).await.unwrap();
        wait(10 * MINUTE).await;
        assert_eq!(count(&events), 0);
        system.answer(Check::Met);
        wait(2 * MINUTE).await;
        assert_eq!(count(&events), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_deadline_passed_during_sleep_runs_at_the_next_tick() {
        let backend = backend(&Arc::default(), None);
        let events = worker(&backend, TaskResult::Success).await;
        backend
            .register(request("asleep", 60 * MINUTE))
            .await
            .unwrap();
        wait(SECOND).await;
        *backend.inner.clock.jump.lock().unwrap() = 61 * MINUTE;
        wait(31 * SECOND).await;
        assert_eq!(count(&events), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn work_that_asks_to_outlive_the_app_needs_a_system_that_can() {
        let backend = LocalBackend::new(Limits::default());
        let kept = WorkRequest {
            stop_on_terminate: Some(false),
            ..request("kept", MINUTE)
        };
        assert_eq!(
            backend.register(kept).await.unwrap_err().kind(),
            ErrorKind::NotAvailable
        );
        assert_eq!(backend.work_info("kept").await, Ok(None));
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_system_registration_leaves_no_work_behind() {
        let system = Arc::<Scripted>::default();
        system.refuse_apply.store(true, Ordering::SeqCst);
        let backend = backend(&system, None);
        let error = backend.register(request("refused", MINUTE)).await;
        assert_eq!(error.unwrap_err().kind(), ErrorKind::Backend);
        assert_eq!(backend.work_info("refused").await, Ok(None));
    }

    fn saved(name: &str) -> (std::path::PathBuf, impl Fn() -> Store) {
        let dir = std::env::temp_dir().join(format!("nsh-bg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = dir.clone();
        (dir, move || Store::new(store.clone(), "boot".to_owned()))
    }

    #[tokio::test(start_paused = true)]
    async fn persisted_work_runs_after_a_restart_and_can_be_removed() {
        let (dir, store) = saved("restart");
        let system = Arc::<Scripted>::default();
        let first = backend(&system, Some(store()));
        let kept = WorkRequest {
            stop_on_terminate: Some(false),
            ..request("kept", 5 * MINUTE)
        };
        first.register(kept).await.unwrap();
        first.register(request("lost", 5 * MINUTE)).await.unwrap();
        assert!(system.plans.lock().unwrap().last().unwrap()[0].persist);
        drop(first);

        let second = backend(&system, Some(store()));
        assert_eq!(second.work_info("lost").await, Ok(None));
        assert_eq!(state(&second, "kept").await, WorkState::Scheduled);
        let events = worker(&second, TaskResult::Pending).await;
        wait(5 * MINUTE + SECOND).await;
        assert_eq!(count(&events), 1);

        second.remove_persistent().await.unwrap();
        assert!(system.removed.load(Ordering::SeqCst));
        assert_eq!(second.work_info("kept").await, Ok(None));
        assert!(!dir.join("jobs.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_system_wake_runs_due_work_and_reports_when_it_is_done() {
        let system = Arc::<Scripted>::default();
        system.answer(Check::LeaveToOs);
        let backend = backend(&system, None);
        let events = worker(&backend, TaskResult::Pending).await;
        let idle = WorkRequest {
            constraints: Some(Constraints {
                requires_device_idle: true,
                ..Constraints::default()
            }),
            ..request("idle", Duration::ZERO)
        };
        backend.register(idle).await.unwrap();
        wait(MINUTE).await;
        assert_eq!(count(&events), 0);

        let mut woken = Vec::new();
        backend
            .inner
            .os_wake(|_, _| true, Some("job"), |keys| woken = keys);
        assert_eq!(woken, ["work:idle"]);
        wait(SECOND).await;
        assert_eq!(count(&events), 1);
        assert!(
            system
                .completed
                .lock()
                .unwrap()
                .iter()
                .all(|(key, _)| key == "job")
        );
        backend.finish("idle").await.unwrap();
        assert!(
            system
                .completed
                .lock()
                .unwrap()
                .contains(&("work:idle".to_owned(), true))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_system_wake_also_waits_for_work_that_is_already_running() {
        let system = Arc::<Scripted>::default();
        let backend = backend(&system, None);
        worker(&backend, TaskResult::Pending).await;
        backend
            .register(request("busy", Duration::ZERO))
            .await
            .unwrap();
        wait(SECOND).await;
        let mut woken = Vec::new();
        backend
            .inner
            .os_wake(|_, _| true, None, |keys| woken = keys);
        assert_eq!(woken, ["work:busy"]);
        wait(2 * MINUTE).await;
        assert!(system.completed.lock().unwrap().is_empty());
        backend.finish("busy").await.unwrap();
        assert_eq!(
            *system.completed.lock().unwrap(),
            [("work:busy".to_owned(), true)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_expired_system_job_times_out_its_runs_and_retries_them() {
        let system = Arc::<Scripted>::default();
        let backend = backend(&system, None);
        let (events, timeouts) = watched_worker(&backend).await;
        backend
            .register(request("long", Duration::ZERO))
            .await
            .unwrap();
        wait(SECOND).await;
        backend.inner.os_expired(|key| key == "work:long");
        assert_eq!(count(&events), 1);
        assert_eq!(count(&timeouts), 1);
        assert!(timeouts.lock().unwrap()[0].timed_out);
        assert_eq!(state(&backend, "long").await, WorkState::Scheduled);
        wait(31 * SECOND).await;
        assert_eq!(count(&events), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_that_times_out_is_not_run_again() {
        let backend = backend(&Arc::default(), None).with_run_timeout(MINUTE);
        let (fetched, fetch) = crate::testing::recording();
        backend
            .configure(FetchConfig::default(), fetch)
            .await
            .unwrap();
        let (events, timeouts) = watched_worker(&backend).await;
        backend
            .register(request("slow", Duration::ZERO))
            .await
            .unwrap();
        wait(2 * MINUTE).await;
        assert_eq!(state(&backend, "slow").await, WorkState::Failed);
        assert_eq!(count(&events), 1);
        assert_eq!(count(&timeouts), 1);
        assert_eq!(count(&fetched), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_timeout_handler_nothing_runs_on_a_timeout() {
        let backend = backend(&Arc::default(), None).with_run_timeout(MINUTE);
        let events = worker(&backend, TaskResult::Pending).await;
        backend
            .register(request("slow", Duration::ZERO))
            .await
            .unwrap();
        wait(2 * MINUTE).await;
        assert_eq!(state(&backend, "slow").await, WorkState::Failed);
        assert_eq!(count(&events), 1);
    }
}
