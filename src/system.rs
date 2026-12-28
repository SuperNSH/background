use std::time::Duration;

use crate::{
    error::{BackgroundError, ErrorKind},
    options::{Constraints, ForegroundOptions, NetworkType, Status},
};

#[cfg_attr(
    not(any(target_os = "android", target_os = "ios", test)),
    allow(dead_code)
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    Met,
    Unmet,
    LeaveToOs,
}

#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Planned {
    pub key: String,
    pub due_ms: u64,
    pub flex_ms: u64,
    pub period_ms: Option<u64>,
    pub constraints: Constraints,
    pub persist: bool,
    pub reboot: bool,
    pub headless: bool,
    pub alarm: bool,
    pub health: bool,
}

pub(crate) trait System: Send + Sync {
    fn status(&self) -> Status {
        Status::Available
    }

    fn check(&self, constraints: &Constraints) -> Check {
        let _ = constraints;
        Check::Met
    }

    fn persistence(&self) -> Result<(), BackgroundError> {
        Err(BackgroundError::new(ErrorKind::NotAvailable))
    }

    fn apply(&self, plan: &[Planned]) -> Result<(), BackgroundError> {
        let _ = plan;
        Ok(())
    }

    fn remove_all(&self) -> Result<(), BackgroundError> {
        Ok(())
    }

    fn completed(&self, key: &str, success: bool) {
        let _ = (key, success);
    }

    fn launched_in_background(&self) -> bool {
        false
    }

    fn terminate(&self) {}

    fn start_foreground(&self, options: &ForegroundOptions) -> Result<(), BackgroundError> {
        let _ = options;
        Err(BackgroundError::new(ErrorKind::NotAvailable))
    }

    fn stop_foreground(&self) -> Result<(), BackgroundError> {
        Ok(())
    }

    fn run_timeout(&self) -> Duration {
        Duration::from_secs(10 * 60)
    }
}

pub(crate) struct InProcess;

impl System for InProcess {}

#[cfg_attr(any(target_os = "android", not(any(unix, windows))), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Conditions {
    pub connected: bool,
    pub metered: bool,
    pub roaming: bool,
    pub cellular: bool,
    pub charging: bool,
    pub battery_low: bool,
    pub idle: bool,
    pub storage_low: bool,
}

#[cfg_attr(target_os = "android", allow(dead_code))]
impl Conditions {
    pub(crate) fn meet(&self, constraints: &Constraints) -> Check {
        let network = match constraints.required_network_type {
            None | Some(NetworkType::None) => true,
            Some(NetworkType::Any) => self.connected,
            Some(NetworkType::Unmetered) => self.connected && !self.metered,
            Some(NetworkType::NotRoaming) => self.connected && !self.roaming,
            Some(NetworkType::Cellular) => self.connected && self.cellular,
        };
        let met = network
            && (!constraints.requires_charging || self.charging)
            && (!constraints.requires_battery_not_low || !self.battery_low)
            && (!constraints.requires_device_idle || self.idle)
            && (!constraints.requires_storage_not_low || !self.storage_low);
        if met { Check::Met } else { Check::Unmet }
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    test
))]
pub(crate) fn low_storage(free: u64, total: u64) -> bool {
    free < (total / 20).min(500 * 1024 * 1024)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios"))]
fn wide(value: impl Into<u64>) -> u64 {
    value.into()
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "ios"))]
pub(crate) fn storage_low_at(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let existing = path.ancestors().find(|path| path.exists());
    let Some(Ok(path)) = existing.map(|path| std::ffi::CString::new(path.as_os_str().as_bytes()))
    else {
        return false;
    };
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path is NUL-terminated and the struct is valid for writes.
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: statvfs succeeded, so it filled the struct.
    let stats = unsafe { stats.assume_init() };
    let block = wide(stats.f_frsize);
    low_storage(
        wide(stats.f_bavail).saturating_mul(block),
        wide(stats.f_blocks).saturating_mul(block),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: Conditions = Conditions {
        connected: true,
        metered: false,
        roaming: false,
        cellular: false,
        charging: true,
        battery_low: false,
        idle: true,
        storage_low: false,
    };

    fn network(kind: NetworkType) -> Constraints {
        Constraints {
            required_network_type: Some(kind),
            ..Constraints::default()
        }
    }

    #[test]
    fn storage_is_low_under_a_twentieth_of_the_disk_capped_at_half_a_gibibyte() {
        const GIB: u64 = 1 << 30;
        assert!(low_storage(GIB / 4, 1000 * GIB));
        assert!(!low_storage(GIB, 1000 * GIB));
        assert!(low_storage(GIB / 10, 4 * GIB));
        assert!(!low_storage(GIB / 4, 4 * GIB));
    }

    #[test]
    fn each_constraint_is_held_against_its_own_condition() {
        let cases = [
            (
                network(NetworkType::Any),
                Conditions {
                    connected: false,
                    ..GOOD
                },
            ),
            (
                network(NetworkType::Unmetered),
                Conditions {
                    metered: true,
                    ..GOOD
                },
            ),
            (
                network(NetworkType::NotRoaming),
                Conditions {
                    roaming: true,
                    ..GOOD
                },
            ),
            (network(NetworkType::Cellular), GOOD),
            (
                Constraints {
                    requires_charging: true,
                    ..Constraints::default()
                },
                Conditions {
                    charging: false,
                    ..GOOD
                },
            ),
            (
                Constraints {
                    requires_battery_not_low: true,
                    ..Constraints::default()
                },
                Conditions {
                    battery_low: true,
                    ..GOOD
                },
            ),
            (
                Constraints {
                    requires_device_idle: true,
                    ..Constraints::default()
                },
                Conditions {
                    idle: false,
                    ..GOOD
                },
            ),
            (
                Constraints {
                    requires_storage_not_low: true,
                    ..Constraints::default()
                },
                Conditions {
                    storage_low: true,
                    ..GOOD
                },
            ),
        ];
        for (constraints, conditions) in cases {
            assert_eq!(
                conditions.meet(&constraints),
                Check::Unmet,
                "{constraints:?}"
            );
            assert_eq!(conditions.meet(&Constraints::default()), Check::Met);
        }
        assert_eq!(GOOD.meet(&network(NetworkType::Unmetered)), Check::Met);
        assert_eq!(
            Conditions {
                cellular: true,
                ..GOOD
            }
            .meet(&network(NetworkType::Cellular)),
            Check::Met
        );
    }
}
