#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
mod desktop;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod unsupported;
#[cfg(target_os = "windows")]
mod windows;

pub use unsupported::UnsupportedBackend;

use std::sync::{Arc, OnceLock};

use crate::backend::Backend;
#[cfg(not(target_arch = "wasm32"))]
use crate::local::{Limits, LocalBackend};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn limits() -> Limits {
    let floored = cfg!(any(target_vendor = "apple", target_os = "android"));
    Limits {
        min_fetch_interval: std::time::Duration::from_secs(if floored { 15 * 60 } else { 0 }),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn local() -> Arc<LocalBackend> {
    static LOCAL: OnceLock<Arc<LocalBackend>> = OnceLock::new();
    LOCAL.get_or_init(|| Arc::new(build())).clone()
}

#[cfg(not(target_arch = "wasm32"))]
fn build() -> LocalBackend {
    #[cfg(target_os = "android")]
    let backend = android::backend();
    #[cfg(target_os = "ios")]
    let backend = ios::backend();
    #[cfg(target_os = "linux")]
    let backend = linux::backend();
    #[cfg(target_os = "macos")]
    let backend = macos::backend();
    #[cfg(target_os = "windows")]
    let backend = windows::backend();
    #[cfg(not(any(
        target_os = "android",
        target_os = "ios",
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    )))]
    let backend = LocalBackend::new(limits());
    backend
}

pub(crate) fn shared() -> Arc<dyn Backend> {
    static SHARED: OnceLock<Arc<dyn Backend>> = OnceLock::new();
    SHARED
        .get_or_init(|| {
            #[cfg(not(target_arch = "wasm32"))]
            let backend: Arc<dyn Backend> = local();
            #[cfg(target_arch = "wasm32")]
            let backend: Arc<dyn Backend> = Arc::new(UnsupportedBackend);
            backend
        })
        .clone()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::time::Duration;

    #[test]
    fn apple_and_android_keep_the_fifteen_minute_floor() {
        let floor = super::limits().min_fetch_interval;
        if cfg!(any(target_vendor = "apple", target_os = "android")) {
            assert_eq!(floor, Duration::from_secs(15 * 60));
        } else {
            assert_eq!(floor, Duration::ZERO);
        }
    }
}
