use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    panic::catch_unwind,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::Duration,
};

use block2::{Block, RcBlock};
use objc2::{
    msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject},
};
use objc2_foundation::{NSArray, NSBundle, NSDate, NSError, NSProcessInfo, NSString};

use super::apple;
use crate::{
    job::{Spec, Store},
    local::LocalBackend,
    options::{Constraints, NetworkType, Status},
    system::{Check, Conditions, Planned, System, storage_low_at},
};

const REFRESH: &str = "dev.supernsh.background.refresh";
const PROCESSING: &str = "dev.supernsh.background.processing";
const KINDS: [&str; 2] = [REFRESH, PROCESSING];
const MAIN_WAIT: Duration = Duration::from_secs(2);

#[link(name = "BackgroundTasks", kind = "framework")]
unsafe extern "C" {}

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {}

unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async(queue: *const c_void, block: &Block<dyn Fn()>);
    fn pthread_main_np() -> i32;
}

static REGISTERED: AtomicU8 = AtomicU8::new(0);

#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static REGISTER_AT_LAUNCH: extern "C" fn() = register_at_launch;

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Task(Retained<AnyObject>);

// SAFETY: a BGTask may be completed from any thread.
unsafe impl Send for Task {}

struct Running {
    task: Task,
    waiting: BTreeSet<String>,
    succeeded: bool,
}

#[derive(Clone, Copy)]
struct Device {
    charging: bool,
    level: f32,
    refresh: isize,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            charging: false,
            level: -1.0,
            refresh: 2,
        }
    }
}

#[derive(Default)]
pub(crate) struct BackgroundTasks {
    running: Mutex<BTreeMap<&'static str, Running>>,
    submitted: Mutex<BTreeMap<&'static str, Option<Request>>>,
    device: Arc<Mutex<Device>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Request {
    due_ms: u64,
    network: bool,
    power: bool,
}

fn system() -> Arc<BackgroundTasks> {
    static SYSTEM: OnceLock<Arc<BackgroundTasks>> = OnceLock::new();
    SYSTEM
        .get_or_init(|| {
            let system = Arc::<BackgroundTasks>::default();
            system.read_device(None);
            system
        })
        .clone()
}

pub(crate) fn backend() -> LocalBackend {
    let store = std::env::var_os("HOME").map(|home| {
        let dir = PathBuf::from(home).join("Library/Application Support/nsh-background");
        Store::new(dir, apple::boot_id())
    });
    LocalBackend::on_system(super::limits(), system(), store)
}

fn kind(constraints: &Constraints, health: bool) -> &'static str {
    let network = constraints
        .required_network_type
        .is_some_and(|network| network != NetworkType::None);
    if network || constraints.requires_charging || constraints.requires_device_idle || health {
        PROCESSING
    } else {
        REFRESH
    }
}

fn kind_of(spec: &Spec) -> &'static str {
    kind(&spec.constraints, spec.health)
}

fn request(plan: &[Planned], wanted: &str) -> Option<Request> {
    let jobs = || {
        plan.iter()
            .filter(|job| kind(&job.constraints, job.health) == wanted)
    };
    let first = jobs().min_by_key(|job| job.due_ms)?;
    Some(Request {
        due_ms: first.due_ms,
        network: first
            .constraints
            .required_network_type
            .is_some_and(|network| network != NetworkType::None),
        power: first.constraints.requires_charging,
    })
}

fn scheduler() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"BGTaskScheduler")?;
    // SAFETY: the class method takes no arguments and returns the shared scheduler.
    unsafe { msg_send![class, sharedScheduler] }
}

fn registered(identifier: &str) -> bool {
    let bit = 1_u8 << u8::from(identifier == PROCESSING);
    REGISTERED.load(Ordering::SeqCst) & bit != 0
}

fn submit(identifier: &str, wanted: Option<Request>) {
    if !registered(identifier) {
        return;
    }
    let Some(scheduler) = scheduler() else {
        return;
    };
    let name = NSString::from_str(identifier);
    let Some(wanted) = wanted else {
        // SAFETY: the argument is a task identifier.
        let () = unsafe { msg_send![&scheduler, cancelTaskRequestWithIdentifier: &*name] };
        return;
    };
    let processing = identifier == PROCESSING;
    let class = if processing {
        c"BGProcessingTaskRequest"
    } else {
        c"BGAppRefreshTaskRequest"
    };
    let Some(class) = AnyClass::get(class) else {
        return;
    };
    // SAFETY: both request classes are created with an identifier and take these
    // properties; processing requests alone take the two requirements.
    unsafe {
        let allocated: objc2::rc::Allocated<AnyObject> = msg_send![class, alloc];
        let request: Retained<AnyObject> = msg_send![allocated, initWithIdentifier: &*name];
        let begin = NSDate::dateWithTimeIntervalSince1970(wanted.due_ms as f64 / 1000.0);
        let () = msg_send![&request, setEarliestBeginDate: &*begin];
        if processing {
            let () = msg_send![&request, setRequiresNetworkConnectivity: wanted.network];
            let () = msg_send![&request, setRequiresExternalPower: wanted.power];
        }
        let submitted: Result<(), Retained<NSError>> =
            msg_send![&scheduler, submitTaskRequest: &*request, error: _];
        if let Err(error) = submitted {
            log::warn!("nsh-background: iOS did not take the task request: {error}");
        }
    }
}

impl BackgroundTasks {
    fn read_device(&self, done: Option<mpsc::Sender<()>>) {
        let device = self.device.clone();
        let read = move || {
            autoreleasepool(|_| {
                let mut read = *held(&device);
                if let Some(class) = AnyClass::get(c"UIDevice") {
                    // SAFETY: the main thread may use UIDevice, and these are its properties.
                    unsafe {
                        let current: Retained<AnyObject> = msg_send![class, currentDevice];
                        let () = msg_send![&current, setBatteryMonitoringEnabled: true];
                        let state: isize = msg_send![&current, batteryState];
                        read.charging = state == 2 || state == 3;
                        read.level = msg_send![&current, batteryLevel];
                    }
                }
                if let Some(class) = AnyClass::get(c"UIApplication") {
                    // SAFETY: the main thread may use UIApplication; it is nil outside an app.
                    unsafe {
                        let app: Option<Retained<AnyObject>> = msg_send![class, sharedApplication];
                        if let Some(app) = app {
                            read.refresh = msg_send![&app, backgroundRefreshStatus];
                        }
                    }
                }
                *held(&device) = read;
            });
            if let Some(done) = &done {
                let _ = done.send(());
            }
        };
        // SAFETY: asks only whether this is the main thread.
        if unsafe { pthread_main_np() } != 0 {
            read();
        } else {
            let block = RcBlock::new(read);
            // SAFETY: the main queue lives as long as the process and copies the block.
            unsafe { dispatch_async(&raw const _dispatch_main_q, &block) };
        }
    }

    fn finish(&self, identifier: &str, succeeded: bool) {
        let running = held(&self.running).remove(identifier);
        if let Some(running) = running {
            // SAFETY: the task came from the launch handler and is completed once,
            // because it was just removed.
            let () = unsafe { msg_send![&running.task.0, setTaskCompletedWithSuccess: succeeded] };
        }
    }
}

impl System for BackgroundTasks {
    fn status(&self) -> Status {
        let (done, read) = mpsc::channel();
        self.read_device(Some(done));
        let _ = read.recv_timeout(MAIN_WAIT);
        match held(&self.device).refresh {
            0 => Status::Restricted,
            1 => Status::Denied,
            _ => Status::Available,
        }
    }

    fn check(&self, constraints: &Constraints) -> Check {
        if *constraints == Constraints::default() {
            return Check::Met;
        }
        if constraints.requires_device_idle {
            return Check::LeaveToOs;
        }
        self.read_device(None);
        let device = *held(&self.device);
        let network = apple::network();
        let saving = NSProcessInfo::processInfo().isLowPowerModeEnabled();
        let drained = !device.charging && device.level >= 0.0 && device.level <= 0.15;
        let data = std::env::var_os("HOME").map(PathBuf::from);
        Conditions {
            connected: network.connected,
            metered: network.metered,
            roaming: network.cellular,
            cellular: network.cellular,
            charging: device.charging,
            battery_low: saving || drained,
            idle: false,
            storage_low: data.is_some_and(|data| storage_low_at(&data)),
        }
        .meet(constraints)
    }

    fn persistence(&self) -> Result<(), crate::error::BackgroundError> {
        Ok(())
    }

    fn apply(&self, plan: &[Planned]) -> Result<(), crate::error::BackgroundError> {
        autoreleasepool(|_| {
            for identifier in KINDS {
                let wanted = request(plan, identifier);
                let mut submitted = held(&self.submitted);
                if submitted.get(identifier) != Some(&wanted) {
                    submit(identifier, wanted);
                    submitted.insert(identifier, wanted);
                }
            }
        });
        Ok(())
    }

    fn remove_all(&self) -> Result<(), crate::error::BackgroundError> {
        held(&self.submitted).clear();
        autoreleasepool(|_| {
            for identifier in KINDS {
                submit(identifier, None);
            }
        });
        Ok(())
    }

    fn completed(&self, key: &str, succeeded: bool) {
        for identifier in KINDS {
            let done = {
                let mut running = held(&self.running);
                running.get_mut(identifier).is_some_and(|running| {
                    let waited = running.waiting.remove(key);
                    running.succeeded &= succeeded || !waited;
                    waited && running.waiting.is_empty()
                })
            };
            if done {
                let succeeded = held(&self.running)
                    .get(identifier)
                    .is_some_and(|running| running.succeeded);
                self.finish(identifier, succeeded);
            }
        }
    }
}

fn launched(identifier: &'static str, task: *mut AnyObject) {
    // SAFETY: the launch handler is given a live task.
    let Some(task) = (unsafe { Retained::retain(task) }) else {
        return;
    };
    let backend = super::local();
    let system = system();
    held(&system.running).insert(
        identifier,
        Running {
            task: Task(task.clone()),
            waiting: BTreeSet::new(),
            succeeded: true,
        },
    );
    held(&system.submitted).remove(identifier);
    if !backend.inner.heard() {
        crate::headless::run();
    }
    let expired = {
        let backend = backend.clone();
        let system = system.clone();
        RcBlock::new(move || {
            let waiting = held(&system.running)
                .get(identifier)
                .map(|running| running.waiting.clone())
                .unwrap_or_default();
            backend.inner.os_expired(|key| waiting.contains(key));
            system.finish(identifier, false);
        })
    };
    // SAFETY: the task copies the block.
    let () = unsafe { msg_send![&task, setExpirationHandler: &*expired] };
    backend.inner.os_wake(
        |_, job| kind_of(&job.spec) == identifier,
        None,
        |woken| {
            if woken.is_empty() {
                system.finish(identifier, true);
            } else if let Some(running) = held(&system.running).get_mut(identifier) {
                running.waiting = woken.into_iter().collect();
            }
        },
    );
}

extern "C" fn register_at_launch() {
    let _ = catch_unwind(|| autoreleasepool(|_| register()));
}

fn register() {
    let key = NSString::from_str("BGTaskSchedulerPermittedIdentifiers");
    let bundle = NSBundle::mainBundle();
    // SAFETY: reads one value of the Info.plist, an array of strings when set.
    let permitted: Option<Retained<NSArray<NSString>>> =
        unsafe { msg_send![&bundle, objectForInfoDictionaryKey: &*key] };
    let Some(permitted) = permitted else {
        return;
    };
    let Some(scheduler) = scheduler() else {
        return;
    };
    for (index, identifier) in KINDS.into_iter().enumerate() {
        let name = NSString::from_str(identifier);
        if !permitted.containsObject(&name) {
            continue;
        }
        let handler = RcBlock::new(move |task: *mut AnyObject| launched(identifier, task));
        let queue: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: this runs before the app finishes launching, once per identifier;
        // a null queue is the scheduler's own, and it keeps the block.
        let taken: bool = unsafe {
            msg_send![
                &scheduler,
                registerForTaskWithIdentifier: &*name,
                usingQueue: queue,
                launchHandler: &*handler
            ]
        };
        if taken {
            REGISTERED.fetch_or(1 << index, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planned(due_ms: u64, constraints: Constraints) -> Planned {
        Planned {
            key: format!("work:{due_ms}"),
            due_ms,
            flex_ms: 0,
            period_ms: None,
            constraints,
            persist: false,
            reboot: false,
            headless: false,
            alarm: false,
            health: false,
        }
    }

    #[test]
    fn work_that_needs_power_or_network_asks_for_a_processing_task() {
        let charging = Constraints {
            requires_charging: true,
            ..Constraints::default()
        };
        let plan = [
            planned(9, Constraints::default()),
            planned(5, Constraints::default()),
            planned(7, charging),
        ];
        assert_eq!(
            request(&plan, REFRESH),
            Some(Request {
                due_ms: 5,
                network: false,
                power: false
            })
        );
        assert_eq!(
            request(&plan, PROCESSING),
            Some(Request {
                due_ms: 7,
                network: false,
                power: true
            })
        );
        assert_eq!(request(&[], REFRESH), None);
    }

    #[test]
    fn a_process_without_an_app_bundle_registers_nothing_and_still_answers() {
        register();
        assert!(!registered(REFRESH));
        let system = BackgroundTasks::default();
        assert_eq!(system.status(), Status::Available);
        system.apply(&[planned(5, Constraints::default())]).unwrap();
        system.remove_all().unwrap();
    }
}
