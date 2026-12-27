use std::sync::{Arc, OnceLock};

use crate::{
    backend::{Backend, CancelBy, TaskEvent, WorkKind, WorkRequest, resolve_now},
    error::{BackgroundError, ErrorKind},
    options::{ExistingPeriodicWorkPolicy, ExistingWorkPolicy, TaskResult, WorkInfo},
};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OneOffOptions {
    pub input: crate::options::Input,
    pub initial_delay: Option<std::time::Duration>,
    pub constraints: Option<crate::options::Constraints>,
    pub existing_work_policy: Option<ExistingWorkPolicy>,
    pub backoff_policy: Option<crate::options::BackoffPolicy>,
    pub backoff_policy_delay: Option<std::time::Duration>,
    pub tag: Option<String>,
    pub stop_on_terminate: Option<bool>,
    pub start_on_boot: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PeriodicOptions {
    pub frequency: Option<std::time::Duration>,
    pub flex_interval: Option<std::time::Duration>,
    pub input: crate::options::Input,
    pub initial_delay: Option<std::time::Duration>,
    pub constraints: Option<crate::options::Constraints>,
    pub existing_periodic_work_policy: Option<ExistingPeriodicWorkPolicy>,
    pub backoff_policy: Option<crate::options::BackoffPolicy>,
    pub backoff_policy_delay: Option<std::time::Duration>,
    pub tag: Option<String>,
    pub stop_on_terminate: Option<bool>,
    pub start_on_boot: Option<bool>,
}

#[derive(Clone)]
pub struct Workmanager {
    backend: Arc<dyn Backend>,
}

impl Workmanager {
    fn checked(name: &str) -> Result<(), BackgroundError> {
        if name.trim().is_empty() {
            Err(BackgroundError::new(ErrorKind::InvalidArgument))
        } else {
            Ok(())
        }
    }

    pub fn new() -> Self {
        static PLATFORM: OnceLock<Workmanager> = OnceLock::new();
        PLATFORM
            .get_or_init(|| Self {
                backend: crate::platform::shared(),
            })
            .clone()
    }

    pub fn with_backend(backend: impl Backend + 'static) -> Self {
        Self {
            backend: Arc::new(backend),
        }
    }

    pub fn execute(
        &self,
        handler: impl Fn(TaskEvent) -> TaskResult + Send + Sync + 'static,
    ) -> Result<(), BackgroundError> {
        resolve_now(self.backend.execute(Arc::new(handler), None))
    }

    pub fn execute_with_timeout(
        &self,
        handler: impl Fn(TaskEvent) -> TaskResult + Send + Sync + 'static,
        on_timeout: impl Fn(TaskEvent) + Send + Sync + 'static,
    ) -> Result<(), BackgroundError> {
        resolve_now(
            self.backend
                .execute(Arc::new(handler), Some(Arc::new(on_timeout))),
        )
    }

    pub fn register_one_off_task(
        &self,
        unique_name: &str,
        task_name: &str,
        options: OneOffOptions,
    ) -> Result<(), BackgroundError> {
        if unique_name.trim().is_empty() || task_name.trim().is_empty() {
            return Err(BackgroundError::new(ErrorKind::InvalidArgument));
        }
        let OneOffOptions {
            input,
            initial_delay,
            constraints,
            existing_work_policy,
            backoff_policy,
            backoff_policy_delay,
            tag,
            stop_on_terminate,
            start_on_boot,
        } = options;
        let request = WorkRequest {
            kind: WorkKind::OneOff,
            unique_name: unique_name.to_owned(),
            task_name: task_name.to_owned(),
            input,
            initial_delay,
            frequency: None,
            flex_interval: None,
            constraints,
            existing_work_policy,
            existing_periodic_work_policy: None,
            backoff_policy,
            backoff_policy_delay,
            tag,
            stop_on_terminate,
            start_on_boot,
        };
        resolve_now(self.backend.register(request))
    }

    pub fn register_periodic_task(
        &self,
        unique_name: &str,
        task_name: &str,
        options: PeriodicOptions,
    ) -> Result<(), BackgroundError> {
        if unique_name.trim().is_empty() || task_name.trim().is_empty() {
            return Err(BackgroundError::new(ErrorKind::InvalidArgument));
        }
        if options
            .frequency
            .is_some_and(|frequency| frequency.is_zero())
        {
            return Err(BackgroundError::new(ErrorKind::InvalidArgument));
        }
        let PeriodicOptions {
            frequency,
            flex_interval,
            input,
            initial_delay,
            constraints,
            existing_periodic_work_policy,
            backoff_policy,
            backoff_policy_delay,
            tag,
            stop_on_terminate,
            start_on_boot,
        } = options;
        let request = WorkRequest {
            kind: WorkKind::Periodic,
            unique_name: unique_name.to_owned(),
            task_name: task_name.to_owned(),
            input,
            initial_delay,
            frequency,
            flex_interval,
            constraints,
            existing_work_policy: None,
            existing_periodic_work_policy,
            backoff_policy,
            backoff_policy_delay,
            tag,
            stop_on_terminate,
            start_on_boot,
        };
        resolve_now(self.backend.register(request))
    }

    pub fn cancel_by_unique_name(&self, unique_name: &str) -> Result<(), BackgroundError> {
        Self::checked(unique_name)?;
        resolve_now(
            self.backend
                .cancel(CancelBy::UniqueName(unique_name.to_owned())),
        )
    }

    pub fn cancel_by_tag(&self, tag: &str) -> Result<(), BackgroundError> {
        Self::checked(tag)?;
        resolve_now(self.backend.cancel(CancelBy::Tag(tag.to_owned())))
    }

    pub fn cancel_all(&self) -> Result<(), BackgroundError> {
        resolve_now(self.backend.cancel(CancelBy::All))
    }

    pub fn is_scheduled_by_unique_name(&self, unique_name: &str) -> Result<bool, BackgroundError> {
        Self::checked(unique_name)?;
        resolve_now(self.backend.is_scheduled(unique_name))
    }

    pub fn get_work_info(&self, unique_name: &str) -> Result<Option<WorkInfo>, BackgroundError> {
        Self::checked(unique_name)?;
        resolve_now(self.backend.work_info(unique_name))
    }
}

impl Default for Workmanager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        fake::FakeBackend,
        options::{BackoffPolicy, Constraints, InputValue, NetworkType, WorkState},
    };

    fn manager() -> (Workmanager, FakeBackend) {
        let backend = FakeBackend::new();
        let work = Workmanager::with_backend(backend.clone());
        (work, backend)
    }

    #[test]
    fn register_refuses_blank_names_without_touching_the_backend() {
        let (work, backend) = manager();
        for unique_name in ["", " "] {
            let error = work
                .register_one_off_task(unique_name, "sync", OneOffOptions::default())
                .unwrap_err();
            assert_eq!(error.code(), "ERR_BACKGROUND_INVALID_ARGUMENT");
        }
        let error = work
            .register_one_off_task("sync-work", "  ", OneOffOptions::default())
            .unwrap_err();
        assert_eq!(error.code(), "ERR_BACKGROUND_INVALID_ARGUMENT");
        assert_eq!(backend.registers(), 0);
    }

    #[test]
    fn register_one_off_builds_the_request() {
        let (work, backend) = manager();
        work.register_one_off_task(
            "sync-work",
            "sync",
            OneOffOptions {
                input: vec![("count".to_owned(), InputValue::Int(3))],
                initial_delay: Some(Duration::from_secs(30)),
                constraints: Some(Constraints {
                    required_network_type: Some(NetworkType::Unmetered),
                    requires_charging: true,
                    ..Constraints::default()
                }),
                existing_work_policy: Some(ExistingWorkPolicy::Replace),
                backoff_policy: Some(BackoffPolicy::Linear),
                backoff_policy_delay: Some(Duration::from_secs(10)),
                tag: Some("uploads".to_owned()),
                stop_on_terminate: None,
                start_on_boot: None,
            },
        )
        .unwrap();
        assert_eq!(backend.registers(), 1);
        let request = backend.last_request().unwrap();
        assert_eq!(request.kind, WorkKind::OneOff);
        assert_eq!(request.unique_name, "sync-work");
        assert_eq!(request.task_name, "sync");
        assert_eq!(
            request.input,
            vec![("count".to_owned(), InputValue::Int(3))]
        );
        assert_eq!(request.initial_delay, Some(Duration::from_secs(30)));
        assert_eq!(request.frequency, None);
        assert_eq!(request.flex_interval, None);
        assert_eq!(
            request.constraints,
            Some(Constraints {
                required_network_type: Some(NetworkType::Unmetered),
                requires_charging: true,
                ..Constraints::default()
            })
        );
        assert_eq!(
            request.existing_work_policy,
            Some(ExistingWorkPolicy::Replace)
        );
        assert_eq!(request.backoff_policy, Some(BackoffPolicy::Linear));
        assert_eq!(request.backoff_policy_delay, Some(Duration::from_secs(10)));
        assert_eq!(request.tag, Some("uploads".to_owned()));
    }

    #[test]
    fn register_periodic_builds_the_request() {
        let (work, backend) = manager();
        work.register_periodic_task(
            "sync-work",
            "sync",
            PeriodicOptions {
                frequency: Some(Duration::from_secs(30 * 60)),
                flex_interval: Some(Duration::from_secs(5 * 60)),
                existing_periodic_work_policy: Some(ExistingPeriodicWorkPolicy::Update),
                ..PeriodicOptions::default()
            },
        )
        .unwrap();
        let request = backend.last_request().unwrap();
        assert_eq!(request.kind, WorkKind::Periodic);
        assert_eq!(request.frequency, Some(Duration::from_secs(30 * 60)));
        assert_eq!(request.flex_interval, Some(Duration::from_secs(5 * 60)));
        assert_eq!(
            request.existing_periodic_work_policy,
            Some(ExistingPeriodicWorkPolicy::Update)
        );
        assert_eq!(request.existing_work_policy, None);
    }

    #[test]
    fn a_timeout_goes_to_its_own_handler() {
        let (work, backend) = manager();
        let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (first, second) = (ran.clone(), ran.clone());
        work.execute_with_timeout(
            move |_| {
                first.lock().unwrap().push("work");
                TaskResult::Success
            },
            move |_| second.lock().unwrap().push("timeout"),
        )
        .unwrap();
        let event = |timed_out| TaskEvent {
            task_id: "sync".to_owned(),
            timed_out,
            input: Vec::new(),
        };
        assert_eq!(backend.emit_work(event(true)), None);
        assert_eq!(backend.emit_work(event(false)), Some(TaskResult::Success));
        assert_eq!(*ran.lock().unwrap(), ["timeout", "work"]);
    }

    #[test]
    fn cancel_and_queries_go_to_the_backend() {
        let (work, backend) = manager();
        backend.set_is_scheduled(true);
        backend.set_work_info(Some(crate::options::WorkInfo {
            unique_name: "sync-work".to_owned(),
            state: WorkState::Running,
            is_periodic: false,
            task_name: Some("sync".to_owned()),
            tags: vec!["uploads".to_owned()],
        }));
        assert_eq!(backend.cancels(), 0);

        work.cancel_by_unique_name("sync-work").unwrap();
        work.cancel_by_tag("uploads").unwrap();
        work.cancel_all().unwrap();
        assert_eq!(backend.cancels(), 3);

        assert!(work.is_scheduled_by_unique_name("sync-work").unwrap());
        let info = work.get_work_info("sync-work").unwrap().unwrap();
        assert_eq!(info.state, WorkState::Running);
        assert_eq!(info.tags, vec!["uploads".to_owned()]);
    }

    #[test]
    fn name_taking_calls_refuse_blank_names_without_touching_the_backend() {
        let (work, backend) = manager();
        for name in ["", "  "] {
            assert_eq!(
                work.cancel_by_unique_name(name).unwrap_err().code(),
                "ERR_BACKGROUND_INVALID_ARGUMENT"
            );
            assert_eq!(
                work.cancel_by_tag(name).unwrap_err().code(),
                "ERR_BACKGROUND_INVALID_ARGUMENT"
            );
            assert_eq!(
                work.is_scheduled_by_unique_name(name).unwrap_err().code(),
                "ERR_BACKGROUND_INVALID_ARGUMENT"
            );
            assert_eq!(
                work.get_work_info(name).unwrap_err().code(),
                "ERR_BACKGROUND_INVALID_ARGUMENT"
            );
        }
        assert_eq!(backend.cancels(), 0);
    }
}
