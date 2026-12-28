use std::{
    future::{Future, ready},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use crate::{
    error::{BackgroundError, ErrorKind},
    options::{
        BackoffPolicy, Constraints, ExistingPeriodicWorkPolicy, ExistingWorkPolicy, FetchConfig,
        ForegroundOptions, Input, Status, TaskConfig, TaskResult, WorkInfo,
    },
};

pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[derive(Debug, Clone, PartialEq)]
pub struct TaskEvent {
    pub task_id: String,
    pub timed_out: bool,
    pub input: Input,
}

pub type TaskHandler = Arc<dyn Fn(TaskEvent) + Send + Sync>;

pub type WorkHandler = Arc<dyn Fn(TaskEvent) -> TaskResult + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelBy {
    UniqueName(String),
    Tag(String),
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkKind {
    OneOff,
    Periodic,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkRequest {
    pub kind: WorkKind,
    pub unique_name: String,
    pub task_name: String,
    pub input: Input,
    pub initial_delay: Option<std::time::Duration>,
    pub frequency: Option<std::time::Duration>,
    pub flex_interval: Option<std::time::Duration>,
    pub constraints: Option<Constraints>,
    pub existing_work_policy: Option<ExistingWorkPolicy>,
    pub existing_periodic_work_policy: Option<ExistingPeriodicWorkPolicy>,
    pub backoff_policy: Option<BackoffPolicy>,
    pub backoff_policy_delay: Option<std::time::Duration>,
    pub tag: Option<String>,
    pub stop_on_terminate: Option<bool>,
    pub start_on_boot: Option<bool>,
}

pub trait Backend: Send + Sync {
    fn status(&self) -> BackendFuture<'_, Result<Status, BackgroundError>>;

    fn configure(
        &self,
        config: FetchConfig,
        handler: TaskHandler,
    ) -> BackendFuture<'_, Result<Status, BackgroundError>>;

    fn start(&self) -> BackendFuture<'_, Result<Status, BackgroundError>>;

    fn stop(&self, task_id: Option<&str>) -> BackendFuture<'_, Result<bool, BackgroundError>>;

    fn schedule_task(&self, config: TaskConfig)
    -> BackendFuture<'_, Result<bool, BackgroundError>>;

    fn finish(&self, task_id: &str) -> BackendFuture<'_, Result<(), BackgroundError>>;

    fn register(&self, request: WorkRequest) -> BackendFuture<'_, Result<(), BackgroundError>>;

    fn is_scheduled(&self, unique_name: &str) -> BackendFuture<'_, Result<bool, BackgroundError>>;

    fn work_info(
        &self,
        unique_name: &str,
    ) -> BackendFuture<'_, Result<Option<WorkInfo>, BackgroundError>>;

    fn cancel(&self, cancel_by: CancelBy) -> BackendFuture<'_, Result<(), BackgroundError>>;

    fn execute(
        &self,
        handler: WorkHandler,
        on_timeout: Option<TaskHandler>,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        drop((handler, on_timeout));
        Box::pin(ready(Err(BackgroundError::new(ErrorKind::NotAvailable))))
    }

    fn finish_with_result(
        &self,
        task_id: &str,
        result: TaskResult,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        let _ = result;
        self.finish(task_id)
    }

    fn start_foreground(
        &self,
        options: ForegroundOptions,
    ) -> BackendFuture<'_, Result<(), BackgroundError>> {
        drop(options);
        Box::pin(ready(Err(BackgroundError::new(ErrorKind::NotAvailable))))
    }

    fn stop_foreground(&self) -> BackendFuture<'_, Result<(), BackgroundError>> {
        Box::pin(ready(Ok(())))
    }

    fn remove_persistent(&self) -> BackendFuture<'_, Result<(), BackgroundError>> {
        let stopped = resolve_now(self.stop(None));
        Box::pin(ready(stopped.map(drop)))
    }

    fn launched_in_background(&self) -> bool {
        false
    }

    fn stay_open(&self) {}
}

pub(crate) fn resolve_now<T>(future: BackendFuture<'_, T>) -> T {
    let mut future = future;
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    match future.as_mut().poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("a backend future must resolve on its first poll"),
    }
}
