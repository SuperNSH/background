use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::options::{Constraints, Input, WorkState};

pub(crate) const FETCH_KEY: &str = "fetch";
pub(crate) const TASK_PREFIX: &str = "task:";
pub(crate) const WORK_PREFIX: &str = "work:";
const LONGEST_MS: u64 = 100 * 365 * 24 * 60 * 60 * 1000;

pub(crate) fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).map_or(LONGEST_MS, |ms| ms.min(LONGEST_MS))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Spec {
    pub event_id: String,
    pub period_ms: Option<u64>,
    pub delay_ms: u64,
    pub flex_ms: u64,
    pub input: Input,
    pub tags: Vec<String>,
    pub constraints: Constraints,
    pub backoff_ms: u64,
    pub linear_backoff: bool,
    pub health: bool,
    pub alarm: bool,
    pub persist: bool,
    pub reboot: bool,
    pub headless: bool,
}

impl Spec {
    pub(crate) fn backoff_after(&self, attempts: u32) -> u64 {
        const SHORTEST: u64 = 10_000;
        const LONGEST: u64 = 5 * 60 * 60 * 1000;
        let base = if self.backoff_ms == 0 {
            30_000
        } else {
            self.backoff_ms.max(SHORTEST)
        };
        let factor = if self.linear_backoff {
            u64::from(attempts.max(1))
        } else {
            1_u64 << attempts.saturating_sub(1).min(32)
        };
        base.saturating_mul(factor).min(LONGEST)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Job {
    pub spec: Spec,
    pub state: WorkState,
    pub due_ms: u64,
    pub attempts: u32,
    pub boot: String,
    #[serde(default)]
    pub queue: Vec<Spec>,
    #[serde(default)]
    pub held: bool,
    #[serde(skip)]
    pub generation: u64,
}

impl Job {
    pub(crate) fn live(&self) -> bool {
        matches!(self.state, WorkState::Scheduled | WorkState::Running)
    }
}

pub(crate) type Jobs = BTreeMap<String, Job>;

pub(crate) struct Store {
    dir: PathBuf,
    boot: String,
}

impl Store {
    pub(crate) fn new(dir: PathBuf, boot: String) -> Self {
        Self { dir, boot }
    }

    pub(crate) fn boot(&self) -> &str {
        &self.boot
    }

    fn file(&self) -> PathBuf {
        self.dir.join("jobs.json")
    }

    fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(&self.dir)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("jobs.lock"))?;
        file.lock()?;
        Ok(file)
    }

    fn read(path: &Path) -> io::Result<Jobs> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log::error!("nsh-background: the saved work is unreadable and is dropped: {error}");
                Jobs::new()
            })),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Jobs::new()),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn load(&self) -> Jobs {
        if !self.file().exists() {
            return Jobs::new();
        }
        let read = self.lock().and_then(|_lock| Self::read(&self.file()));
        let mut jobs = read.unwrap_or_else(|error| {
            log::error!("nsh-background: cannot read the saved work: {error}");
            Jobs::new()
        });
        let stale: Vec<(String, Option<Job>)> = jobs
            .iter()
            .filter(|(_, job)| !job.spec.reboot && job.boot != self.boot)
            .map(|(key, _)| (key.clone(), None))
            .collect();
        for (key, _) in &stale {
            jobs.remove(key);
        }
        if !stale.is_empty()
            && let Err(error) = self.save(&stale)
        {
            log::error!("nsh-background: cannot drop the work of an earlier start: {error}");
        }
        for job in jobs.values_mut() {
            if job.state == WorkState::Running {
                job.state = WorkState::Scheduled;
            }
        }
        jobs
    }

    pub(crate) fn save(&self, changes: &[(String, Option<Job>)]) -> io::Result<()> {
        if changes.iter().all(|(_, job)| job.is_none()) && !self.file().exists() {
            return Ok(());
        }
        let _lock = self.lock()?;
        let mut jobs = Self::read(&self.file())?;
        for (key, job) in changes {
            match job {
                Some(job) => jobs.insert(key.clone(), job.clone()),
                None => jobs.remove(key),
            };
        }
        let next = self.dir.join("jobs.json.next");
        fs::write(&next, serde_json::to_vec(&jobs)?)?;
        fs::rename(next, self.file())
    }

    pub(crate) fn delete(&self) -> io::Result<()> {
        match fs::remove_file(self.file()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(reboot: bool, boot: &str, state: WorkState) -> Job {
        Job {
            spec: Spec {
                event_id: "sync".to_owned(),
                reboot,
                persist: true,
                ..Spec::default()
            },
            state,
            due_ms: 5,
            attempts: 0,
            boot: boot.to_owned(),
            queue: Vec::new(),
            held: false,
            generation: 0,
        }
    }

    #[test]
    fn a_load_drops_work_of_an_earlier_boot_and_reschedules_interrupted_runs() {
        let dir = std::env::temp_dir().join(format!("nsh-bg-store-{}", std::process::id()));
        let store = Store::new(dir.clone(), "now".to_owned());
        store
            .save(&[
                (
                    "work:old".to_owned(),
                    Some(job(false, "before", WorkState::Scheduled)),
                ),
                (
                    "work:boot".to_owned(),
                    Some(job(true, "before", WorkState::Scheduled)),
                ),
                (
                    "work:cut".to_owned(),
                    Some(job(false, "now", WorkState::Running)),
                ),
            ])
            .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.keys().collect::<Vec<_>>(), ["work:boot", "work:cut"]);
        assert_eq!(loaded["work:cut"].state, WorkState::Scheduled);

        store.save(&[("work:cut".to_owned(), None)]).unwrap();
        assert_eq!(store.load().keys().collect::<Vec<_>>(), ["work:boot"]);
        store.delete().unwrap();
        store.delete().unwrap();
        assert!(store.load().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backoff_grows_and_stays_between_ten_seconds_and_five_hours() {
        let spec = Spec::default();
        assert_eq!(spec.backoff_after(1), 30_000);
        assert_eq!(spec.backoff_after(3), 120_000);
        assert_eq!(spec.backoff_after(60), 18_000_000);
        let linear = Spec {
            linear_backoff: true,
            backoff_ms: 1_000,
            ..Spec::default()
        };
        assert_eq!(linear.backoff_after(3), 30_000);
    }
}
