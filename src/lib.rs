mod backend;
mod error;
mod fake;
mod headless;
#[cfg(not(target_arch = "wasm32"))]
mod job;
#[cfg(not(target_arch = "wasm32"))]
mod local;
mod native;
mod options;
mod platform;
mod scheduler;
#[cfg(not(target_arch = "wasm32"))]
mod system;
#[cfg(test)]
pub(crate) mod testing;
mod work;

use nsh_core::prelude::*;

pub use backend::{
    Backend, BackendFuture, CancelBy, TaskEvent, TaskHandler, WorkHandler, WorkKind, WorkRequest,
};
pub use error::{BackgroundError, ErrorKind};
pub use fake::FakeBackend;
#[doc(hidden)]
pub use headless::add as __add_headless;
#[cfg(not(target_arch = "wasm32"))]
pub use local::{Limits, LocalBackend};
pub use native::{
    NativeBackgroundFetch, NativeFetchConfig, NativeOneOffOptions, NativePeriodicOptions,
    NativeTaskConfig, NativeTaskEvent, NativeWorkInfo,
};
pub use options::{
    BackoffPolicy, Constraints, ExistingPeriodicWorkPolicy, ExistingWorkPolicy, FetchConfig,
    ForegroundOptions, ForegroundType, Input, InputValue, NetworkType, Status, TaskConfig,
    TaskResult, TaskType, WorkInfo, WorkState,
};
pub use platform::UnsupportedBackend;
pub use scheduler::{BackgroundFetch, FETCH_TASK_ID};
pub use work::{OneOffOptions, PeriodicOptions, Workmanager};

#[native_module("nsh-background/native")]
fn native(registry: &mut Registry) {
    registry.class::<NativeBackgroundFetch>();
}
