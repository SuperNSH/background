mod backend;
mod error;
mod fake;
#[cfg(not(target_arch = "wasm32"))]
mod local;
mod native;
mod options;
mod platform;
mod scheduler;
#[cfg(test)]
pub(crate) mod testing;
mod work;

use nsh_core::prelude::*;

pub use backend::{
    Backend, BackendFuture, CancelBy, TaskEvent, TaskHandler, WorkKind, WorkRequest,
};
pub use error::{BackgroundError, ErrorKind};
pub use fake::FakeBackend;
#[cfg(not(target_arch = "wasm32"))]
pub use local::{Limits, LocalBackend};
pub use native::{
    NativeBackgroundFetch, NativeFetchConfig, NativeOneOffOptions, NativePeriodicOptions,
    NativeTaskConfig, NativeTaskEvent, NativeWorkInfo,
};
pub use options::{
    BackoffPolicy, Constraints, ExistingPeriodicWorkPolicy, ExistingWorkPolicy, FetchConfig, Input,
    InputValue, NetworkType, Status, TaskConfig, TaskType, WorkInfo, WorkState,
};
pub use platform::UnsupportedBackend;
pub use scheduler::{BackgroundFetch, FETCH_TASK_ID};
pub use work::{OneOffOptions, PeriodicOptions, Workmanager};

#[native_module("nsh-background/native")]
fn native(registry: &mut Registry) {
    registry.class::<NativeBackgroundFetch>();
}
