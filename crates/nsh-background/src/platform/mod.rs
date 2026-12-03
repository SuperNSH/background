#[cfg(target_os = "android")]
pub(crate) mod android;
#[cfg(target_vendor = "apple")]
pub(crate) mod apple;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
mod unsupported;
#[cfg(target_os = "windows")]
pub(crate) mod windows;

pub use unsupported::UnsupportedBackend;

use std::sync::{Arc, OnceLock};

use crate::backend::Backend;

pub(crate) fn default_backend() -> Arc<dyn Backend> {
    #[cfg(target_vendor = "apple")]
    let backend = apple::NativeBackend::new();
    #[cfg(target_os = "android")]
    let backend = android::NativeBackend::new();
    #[cfg(target_os = "linux")]
    let backend = linux::NativeBackend::new();
    #[cfg(target_os = "windows")]
    let backend = windows::NativeBackend::new();
    #[cfg(not(any(
        target_vendor = "apple",
        target_os = "android",
        target_os = "linux",
        target_os = "windows"
    )))]
    let backend = UnsupportedBackend;
    Arc::new(backend)
}

pub(crate) fn shared() -> Arc<dyn Backend> {
    static SHARED: OnceLock<Arc<dyn Backend>> = OnceLock::new();
    SHARED.get_or_init(default_backend).clone()
}
