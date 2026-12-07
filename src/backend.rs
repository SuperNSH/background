use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use crate::{
    error::BackgroundError,
    options::{
        BackoffPolicy, Constraints, ExistingPeriodicWorkPolicy, ExistingWorkPolicy, FetchConfig,
        Input, Status, TaskConfig, WorkInfo,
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
