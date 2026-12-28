use std::time::Duration;

use serde::{Deserialize, Serialize};

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Restricted,
    Denied,
    Available,
}

impl Status {
    pub const fn as_int(self) -> u8 {
        match self {
            Status::Restricted => 0,
            Status::Denied => 1,
            Status::Available => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum NetworkType {
    #[default]
    None,
    Any,
    Unmetered,
    NotRoaming,
    Cellular,
}

impl NetworkType {
    pub const fn as_int(self) -> u8 {
        match self {
            NetworkType::None => 0,
            NetworkType::Any => 1,
            NetworkType::Unmetered => 2,
            NetworkType::NotRoaming => 3,
            NetworkType::Cellular => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TaskType {
    #[default]
    Default,
    HealthResearch,
}

impl TaskType {
    pub const fn as_int(self) -> u8 {
        match self {
            TaskType::Default => 0,
            TaskType::HealthResearch => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchConfig {
    pub minimum_fetch_interval: Duration,
    pub stop_on_terminate: bool,
    pub start_on_boot: bool,
    pub enable_headless: bool,
    pub force_alarm_manager: bool,
    pub required_network_type: NetworkType,
    pub requires_battery_not_low: bool,
    pub requires_storage_not_low: bool,
    pub requires_charging: bool,
    pub requires_device_idle: bool,
}

impl Default for FetchConfig {
    fn default() -> Self {
        Self {
            minimum_fetch_interval: Duration::from_secs(15 * 60),
            stop_on_terminate: true,
            start_on_boot: false,
            enable_headless: false,
            force_alarm_manager: false,
            required_network_type: NetworkType::None,
            requires_battery_not_low: false,
            requires_storage_not_low: false,
            requires_charging: false,
            requires_device_idle: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskConfig {
    pub task_id: String,
    pub delay: Duration,
    pub periodic: bool,
    pub task_type: TaskType,
    pub requires_network_connectivity: bool,
    pub stop_on_terminate: bool,
    pub start_on_boot: bool,
    pub enable_headless: bool,
    pub force_alarm_manager: bool,
    pub required_network_type: NetworkType,
    pub requires_battery_not_low: bool,
    pub requires_storage_not_low: bool,
    pub requires_charging: bool,
    pub requires_device_idle: bool,
}

impl Default for TaskConfig {
    fn default() -> Self {
        let fetch = FetchConfig::default();
        Self {
            task_id: String::new(),
            delay: Duration::ZERO,
            periodic: false,
            task_type: TaskType::Default,
            requires_network_connectivity: false,
            stop_on_terminate: fetch.stop_on_terminate,
            start_on_boot: fetch.start_on_boot,
            enable_headless: fetch.enable_headless,
            force_alarm_manager: fetch.force_alarm_manager,
            required_network_type: fetch.required_network_type,
            requires_battery_not_low: fetch.requires_battery_not_low,
            requires_storage_not_low: fetch.requires_storage_not_low,
            requires_charging: fetch.requires_charging,
            requires_device_idle: fetch.requires_device_idle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Constraints {
    pub requires_battery_not_low: bool,
    pub requires_charging: bool,
    pub requires_device_idle: bool,
    pub requires_storage_not_low: bool,
    pub required_network_type: Option<NetworkType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExistingWorkPolicy {
    Keep,
    Replace,
    Append,
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExistingPeriodicWorkPolicy {
    Keep,
    Replace,
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackoffPolicy {
    Linear,
    Exponential,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkState {
    Scheduled,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkInfo {
    pub unique_name: String,
    pub state: WorkState,
    pub is_periodic: bool,
    pub task_name: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputValue {
    Bool(bool),
    Int(i64),
    Double(f64),
    String(String),
}

pub type Input = Vec<(String, InputValue)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskResult {
    Success,
    Failure,
    Retry,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ForegroundType {
    #[default]
    ShortService,
    DataSync,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForegroundOptions {
    pub title: String,
    pub text: String,
    pub kind: ForegroundType,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_and_kinds_keep_the_references_numbers() {
        assert_eq!(Status::Restricted.as_int(), 0);
        assert_eq!(Status::Denied.as_int(), 1);
        assert_eq!(Status::Available.as_int(), 2);

        assert_eq!(NetworkType::None.as_int(), 0);
        assert_eq!(NetworkType::Any.as_int(), 1);
        assert_eq!(NetworkType::Unmetered.as_int(), 2);
        assert_eq!(NetworkType::NotRoaming.as_int(), 3);
        assert_eq!(NetworkType::Cellular.as_int(), 4);

        assert_eq!(TaskType::Default.as_int(), 0);
        assert_eq!(TaskType::HealthResearch.as_int(), 1);
    }

    #[test]
    fn a_fetch_config_defaults_to_a_quarter_hour_fetch() {
        let config = FetchConfig::default();
        assert_eq!(config.minimum_fetch_interval, Duration::from_secs(15 * 60));
        assert!(config.stop_on_terminate);
        assert!(!config.start_on_boot);
        assert!(!config.enable_headless);
        assert!(!config.force_alarm_manager);
        assert_eq!(config.required_network_type, NetworkType::None);
        assert!(!config.requires_battery_not_low);
        assert!(!config.requires_storage_not_low);
        assert!(!config.requires_charging);
        assert!(!config.requires_device_idle);
    }

    #[test]
    fn a_task_config_and_constraints_default_to_no_conditions() {
        let config = TaskConfig::default();
        assert_eq!(config.task_id, "");
        assert_eq!(config.delay, Duration::ZERO);
        assert!(!config.periodic);
        assert_eq!(config.task_type, TaskType::Default);
        assert!(!config.requires_network_connectivity);
        assert!(config.stop_on_terminate);
        assert!(!config.start_on_boot);
        assert!(!config.enable_headless);
        assert!(!config.force_alarm_manager);
        assert_eq!(config.required_network_type, NetworkType::None);
        assert!(!config.requires_battery_not_low);
        assert!(!config.requires_storage_not_low);
        assert!(!config.requires_charging);
        assert!(!config.requires_device_idle);

        let constraints = Constraints::default();
        assert!(!constraints.requires_battery_not_low);
        assert!(!constraints.requires_charging);
        assert!(!constraints.requires_device_idle);
        assert!(!constraints.requires_storage_not_low);
        assert_eq!(constraints.required_network_type, None);
    }
}
