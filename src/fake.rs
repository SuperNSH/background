use std::{
    future::ready,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use crate::{
    backend::{Backend, BackendFuture, CancelBy, TaskEvent, TaskHandler, WorkHandler, WorkRequest},
    error::BackgroundError,
    options::{FetchConfig, ForegroundOptions, Status, TaskConfig, TaskResult, WorkInfo},
};

#[derive(Clone)]
pub struct FakeBackend {
    state: Arc<Mutex<FakeState>>,
}

struct FakeState {
    status: Status,
    configure_error: Option<BackgroundError>,
    start_error: Option<BackgroundError>,
    stop_answer: bool,
    schedule_answer: bool,
    register_error: Option<BackgroundError>,
    is_scheduled: bool,
    work_info: Option<WorkInfo>,
    cancel_error: Option<BackgroundError>,
    handler: Option<TaskHandler>,
    last_config: Option<FetchConfig>,
    last_request: Option<WorkRequest>,
    configures: usize,
    starts: usize,
    stops: usize,
    schedules: usize,
    finishes: usize,
    registers: usize,
    cancels: usize,
    worker: Option<WorkHandler>,
    on_timeout: Option<TaskHandler>,
    last_result: Option<TaskResult>,
    foreground: Option<ForegroundOptions>,
    foreground_error: Option<BackgroundError>,
    removals: usize,
    launched_in_background: bool,
    stayed_open: bool,
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeState {
                status: Status::Available,
                configure_error: None,
                start_error: None,
                stop_answer: false,
                schedule_answer: false,
                register_error: None,
                is_scheduled: false,
                work_info: None,
                cancel_error: None,
                handler: None,
                last_config: None,
                last_request: None,
                configures: 0,
                starts: 0,
                stops: 0,
                schedules: 0,
                finishes: 0,
                registers: 0,
                cancels: 0,
                worker: None,
                on_timeout: None,
                last_result: None,
                foreground: None,
                foreground_error: None,
                removals: 0,
                launched_in_background: false,
                stayed_open: false,
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_status(&self, status: Status) {
        self.lock().status = status;
    }

    pub fn set_configure_error(&self, error: Option<BackgroundError>) {
        self.lock().configure_error = error;
    }

    pub fn set_start_error(&self, error: Option<BackgroundError>) {
        self.lock().start_error = error;
    }

    pub fn set_stop_answer(&self, answer: bool) {
        self.lock().stop_answer = answer;
    }

    pub fn set_schedule_answer(&self, answer: bool) {
        self.lock().schedule_answer = answer;
    }

    pub fn set_register_error(&self, error: Option<BackgroundError>) {
        self.lock().register_error = error;
    }

    pub fn set_is_scheduled(&self, answer: bool) {
        self.lock().is_scheduled = answer;
    }

    pub fn set_work_info(&self, info: Option<WorkInfo>) {
        self.lock().work_info = info;
    }

    pub fn set_cancel_error(&self, error: Option<BackgroundError>) {
        self.lock().cancel_error = error;
    }

    pub fn configures(&self) -> usize {
        self.lock().configures
    }

    pub fn starts(&self) -> usize {
        self.lock().starts
    }

    pub fn stops(&self) -> usize {
        self.lock().stops
    }

    pub fn schedules(&self) -> usize {
        self.lock().schedules
    }

    pub fn finishes(&self) -> usize {
        self.lock().finishes
    }

    pub fn registers(&self) -> usize {
        self.lock().registers
    }

    pub fn cancels(&self) -> usize {
        self.lock().cancels
    }

    pub fn emit(&self, task_id: impl Into<String>, timed_out: bool, input: crate::options::Input) {
        let handler = self.lock().handler.clone();
        if let Some(handler) = handler {
            handler(TaskEvent {
                task_id: task_id.into(),
                timed_out,
                input,
            });
        }
    }

    pub fn emit_work(&self, event: TaskEvent) -> Option<TaskResult> {
        if event.timed_out {
            let on_timeout = self.lock().on_timeout.clone();
            if let Some(on_timeout) = on_timeout {
                on_timeout(event);
            }
            return None;
        }
        let worker = self.lock().worker.clone();
        worker.map(|worker| worker(event))
    }

    pub fn last_result(&self) -> Option<TaskResult> {
        self.lock().last_result
    }

    pub fn foreground(&self) -> Option<ForegroundOptions> {
        self.lock().foreground.clone()
    }

    pub fn set_foreground_error(&self, error: Option<BackgroundError>) {
        self.lock().foreground_error = error;
    }

    pub fn removals(&self) -> usize {
        self.lock().removals
    }

    pub fn set_launched_in_background(&self, launched: bool) {
        self.lock().launched_in_background = launched;
    }

    pub fn stayed_open(&self) -> bool {
        self.lock().stayed_open
    }

    pub fn has_handler(&self) -> bool {
        self.lock().handler.is_some()
    }

    pub fn last_config(&self) -> Option<FetchConfig> {
        self.lock().last_config
    }

    pub fn last_request(&self) -> Option<WorkRequest> {
        self.lock().last_request.clone()
    }
}

impl Backend for FakeBackend {
    fn status(&self) -> BackendFuture<'_, Result<Status, BackgroundError>> {
        let status = self.lock().status;
        Box::pin(ready(Ok(status)))
    }

    fn configure(
        &self,
        config: FetchConfig,
        handler: TaskHandler,
    ) -> BackendFuture<'_, Result<Status, BackgroundError>> {
        let mut state = self.lock();
        let answer = match state.configure_error.take() {
            Some(error) => Err(error),
            None => Ok(state.status),
        };
        state.configures += 1;
        state.last_config = Some(config);
        state.handler = Some(handler);
        Box::pin(ready(answer))
    }

    fn start(&self) -> BackendFuture<'_, Result<Status, BackgroundError>> {
        let mut state = self.lock();
        let answer = match state.start_error.take() {
            Some(error) => Err(error),
            None => Ok(state.status),
        };
        state.starts += 1;
        Box::pin(ready(answer))
    }

    fn stop(&self, _task_id: Option<&str>) -> BackendFuture<'_, Result<bool, BackgroundError>> {
        let answer = {
            let mut state = self.lock();
            state.stops += 1;
            state.stop_answer
        };
        Box::pin(ready(Ok(answer)))
    }

    fn schedule_task(
        &self,
        _config: TaskConfig,
    ) -> BackendFuture<'_, Result<bool, BackgroundError>> {
        let answer = {
            let mut state = self.lock();
            state.schedules += 1;
            state.schedule_answer
        };
        Box::pin(ready(Ok(answer)))
    }

    fn finish(&self, _task_id: &str) -> BackendFuture<'_, Result<(), BackgroundError>> {
        {
            let mut state = self.lock();
            state.finishes += 1;
        }
        Box::pin(ready(Ok(())))
    }

    fn execute(
        &self,
        handler: WorkHandler,
        on_timeout: Option<TaskHandler>,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        {
            let mut state = self.lock();
            state.worker = Some(handler);
            state.on_timeout = on_timeout;
        }
        Box::pin(ready(Ok(())))
    }

    fn finish_with_result(
        &self,
        _task_id: &str,
        result: TaskResult,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        let mut state = self.lock();
        state.finishes += 1;
        state.last_result = Some(result);
        Box::pin(ready(Ok(())))
    }

    fn start_foreground(
        &self,
        options: ForegroundOptions,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        let mut state = self.lock();
        let answer = match state.foreground_error.take() {
            Some(error) => Err(error),
            None => {
                state.foreground = Some(options);
                Ok(())
            }
        };
        Box::pin(ready(answer))
    }

    fn stop_foreground(&self) -> BackendFuture<'_, Result<(), BackgroundError>> {
        self.lock().foreground = None;
        Box::pin(ready(Ok(())))
    }

    fn remove_persistent(&self) -> BackendFuture<'_, Result<(), BackgroundError>> {
        self.lock().removals += 1;
        Box::pin(ready(Ok(())))
    }

    fn launched_in_background(&self) -> bool {
        self.lock().launched_in_background
    }

    fn stay_open(&self) {
        self.lock().stayed_open = true;
    }

    fn register(&self, request: WorkRequest) -> BackendFuture<'_, Result<(), BackgroundError>> {
        let mut state = self.lock();
        let answer = match state.register_error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        };
        state.registers += 1;
        state.last_request = Some(request);
        Box::pin(ready(answer))
    }

    fn is_scheduled(&self, _unique_name: &str) -> BackendFuture<'_, Result<bool, BackgroundError>> {
        let answer = { self.lock().is_scheduled };
        Box::pin(ready(Ok(answer)))
    }

    fn work_info(
        &self,
        _unique_name: &str,
    ) -> BackendFuture<'_, Result<Option<WorkInfo>, BackgroundError>> {
        let answer = { self.lock().work_info.clone() };
        Box::pin(ready(Ok(answer)))
    }

    fn cancel(&self, _cancel_by: CancelBy) -> BackendFuture<'_, Result<(), BackgroundError>> {
        let mut state = self.lock();
        let answer = match state.cancel_error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        };
        state.cancels += 1;
        Box::pin(ready(answer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backend::resolve_now, options::InputValue};

    #[test]
    fn configure_stores_and_counts_and_emit_fires_the_handler() {
        let backend = FakeBackend::new();
        assert!(!backend.has_handler());

        let (events, handler) = crate::testing::recording();
        let status = resolve_now(backend.configure(FetchConfig::default(), handler)).unwrap();
        assert_eq!(status, Status::Available);
        assert_eq!(backend.configures(), 1);
        assert!(backend.has_handler());
        assert_eq!(
            backend.last_config().unwrap().minimum_fetch_interval,
            FetchConfig::default().minimum_fetch_interval
        );

        backend.emit(
            "sync",
            false,
            vec![("count".to_owned(), InputValue::Int(1))],
        );
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].task_id, "sync");
        assert!(!events[0].timed_out);
        assert_eq!(events[0].input.len(), 1);
    }
}
