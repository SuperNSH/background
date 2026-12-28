use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use std::sync::Arc;

use crate::{
    error::{BackgroundError, ErrorKind},
    options::Constraints,
    system::{Check, Conditions, Planned, System},
};

pub(crate) const BACKGROUND_FLAG: &str = "--nsh-background";
const SHORTEST_REPEAT_MS: u64 = 15 * 60_000;
const LONGEST_REPEAT_MS: u64 = 24 * 60 * 60_000;
const NOTICE_MS: u64 = 60_000;
const CONDITIONS_KEPT: Duration = Duration::from_secs(15);
const COMMAND_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wakeup {
    pub at_ms: u64,
    pub repeat_ms: u64,
    pub reboot: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct App {
    pub name: String,
    pub program: PathBuf,
    pub data: PathBuf,
}

impl App {
    pub(crate) fn new(program: PathBuf, data_root: &Path) -> Option<Self> {
        let stem: String = program
            .file_stem()?
            .to_string_lossy()
            .chars()
            .take(40)
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let hash = program
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .fold(0x811c_9dc5_u32, |hash, byte| {
                (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
            });
        let name = format!("nsh-background-{stem}-{hash:08x}");
        let data = data_root.join("nsh-background").join(&name);
        Some(Self {
            name,
            program,
            data,
        })
    }
}

pub(crate) trait Desktop: Send + Sync {
    fn conditions(&self, app: Option<&App>) -> Conditions;

    fn persistence(&self) -> Result<(), BackgroundError>;

    fn register(&self, app: &App, wakeup: Wakeup, background: bool) -> io::Result<()>;

    fn unregister(&self, app: &App, background: bool) -> io::Result<()>;

    fn before_exit(&self) {}
}

pub(crate) struct DesktopSystem<D> {
    os: D,
    app: Option<App>,
    background: bool,
    conditions: Mutex<Option<(Instant, Conditions)>>,
    alive: Mutex<Option<File>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, crate::job::millis)
}

pub(crate) fn wakeup(plan: &[Planned]) -> Option<Wakeup> {
    let waking = || plan.iter().filter(|job| job.persist && job.headless);
    Some(Wakeup {
        at_ms: waking().map(|job| job.due_ms).min()?,
        repeat_ms: waking()
            .filter_map(|job| job.period_ms)
            .min()
            .unwrap_or(SHORTEST_REPEAT_MS)
            .clamp(SHORTEST_REPEAT_MS, LONGEST_REPEAT_MS),
        reboot: waking().any(|job| job.reboot),
    })
}

impl<D: Desktop> DesktopSystem<D> {
    pub(crate) fn new(os: D, app: Option<App>, background: bool) -> Self {
        Self {
            os,
            app,
            background,
            conditions: Mutex::new(None),
            alive: Mutex::new(None),
        }
    }

    pub(crate) fn claim(&self) -> bool {
        let mut alive = held(&self.alive);
        if alive.is_some() {
            return true;
        }
        let Some(app) = &self.app else {
            return false;
        };
        let file = fs::create_dir_all(&app.data).and_then(|()| {
            File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(app.data.join("alive.lock"))
        });
        match file {
            Ok(file) if file.try_lock().is_ok() => {
                *alive = Some(file);
                true
            }
            _ => false,
        }
    }

    fn change(&self, app: &App, wanted: Option<Wakeup>) -> io::Result<()> {
        let marker = app.data.join("wakeup");
        let registered = fs::read_to_string(&marker).ok();
        let Some(wakeup) = wanted else {
            if registered.is_some() {
                self.os.unregister(app, self.background)?;
                fs::remove_file(marker)?;
            }
            return Ok(());
        };
        let wanted = format!("{} {} {}\n", wakeup.at_ms, wakeup.repeat_ms, wakeup.reboot);
        let now = now_ms();
        let armed_until = registered
            .as_deref()
            .and_then(|text| text.strip_prefix(&wanted))
            .and_then(|until| until.parse::<u64>().ok());
        let at_ms = match armed_until {
            Some(until) if until > now => return Ok(()),
            Some(_) => now.saturating_add(wakeup.repeat_ms),
            None => wakeup.at_ms.max(now.saturating_add(NOTICE_MS)),
        };
        fs::create_dir_all(&app.data)?;
        self.os
            .register(app, Wakeup { at_ms, ..wakeup }, self.background)?;
        let until = at_ms.saturating_add(wakeup.repeat_ms);
        fs::write(marker, format!("{wanted}{until}"))
    }

    fn changed(&self, app: &App, wanted: Option<Wakeup>) -> Result<(), BackgroundError> {
        self.change(app, wanted).map_err(|error| {
            log::error!("nsh-background: the system timer was not changed: {error}");
            BackgroundError::new(ErrorKind::Backend)
        })
    }
}

impl<D: Desktop> System for DesktopSystem<D> {
    fn check(&self, constraints: &Constraints) -> Check {
        if *constraints == Constraints::default() {
            return Check::Met;
        }
        let mut kept = held(&self.conditions);
        let conditions = match *kept {
            Some((at, conditions)) if at.elapsed() < CONDITIONS_KEPT => conditions,
            _ => {
                let conditions = self.os.conditions(self.app.as_ref());
                *kept = Some((Instant::now(), conditions));
                conditions
            }
        };
        conditions.meet(constraints)
    }

    fn persistence(&self) -> Result<(), BackgroundError> {
        if self.app.is_none() {
            return Err(BackgroundError::new(ErrorKind::NotAvailable));
        }
        self.os.persistence()
    }

    fn apply(&self, plan: &[Planned]) -> Result<(), BackgroundError> {
        let wanted = wakeup(plan);
        let Some(app) = &self.app else {
            return Ok(());
        };
        if plan.iter().any(|job| job.persist) {
            self.claim();
        }
        self.changed(app, wanted)
    }

    fn remove_all(&self) -> Result<(), BackgroundError> {
        match &self.app {
            Some(app) => self.changed(app, None),
            None => Ok(()),
        }
    }

    fn launched_in_background(&self) -> bool {
        self.background
    }

    fn terminate(&self) {
        self.os.before_exit();
        std::process::exit(0);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn backend(
    os: impl Desktop + 'static,
    app: Option<App>,
    boot: String,
) -> crate::local::LocalBackend {
    let background = std::env::args_os()
        .skip(1)
        .any(|argument| argument == BACKGROUND_FLAG);
    let store = app
        .as_ref()
        .map(|app| crate::job::Store::new(app.data.clone(), boot));
    let system = DesktopSystem::new(os, app, background);
    if background && !system.claim() {
        std::process::exit(0);
    }
    crate::local::LocalBackend::on_system(super::limits(), Arc::new(system), store)
}

pub(crate) fn run(program: impl AsRef<Path>, arguments: &[&str]) -> io::Result<String> {
    let program = program.as_ref();
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn()?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > COMMAND_WAIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{} did not answer", program.display()),
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut output = Vec::new();
    let mut failure = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_end(&mut output)?;
    }
    if let Some(mut stderr) = child.stderr.take() {
        stderr.read_to_end(&mut failure)?;
    }
    if !status.success() {
        return Err(io::Error::other(format!(
            "{} failed ({status}): {}",
            program.display(),
            String::from_utf8_lossy(&failure).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
pub(crate) fn utc(ms: u64) -> (u64, u64, u64, u64, u64, u64) {
    let seconds = ms / 1000;
    let day_of_era = (seconds / 86_400 + 719_468) % 146_097;
    let era = (seconds / 86_400 + 719_468) / 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (
        year,
        month,
        day,
        seconds % 86_400 / 3600,
        seconds % 3600 / 60,
        seconds % 60,
    )
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
pub(crate) fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn systemd_service(app: &App) -> String {
    let program = app
        .program
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!(
        "[Unit]\nDescription=Background work ({})\n\n\
         [Service]\nType=simple\nExecStart=\"{program}\" {BACKGROUND_FLAG}\n",
        app.name
    )
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn systemd_timer(app: &App, wakeup: Wakeup) -> String {
    let calendar = |ms: u64| {
        let (year, month, day, hour, minute, second) = utc(ms);
        format!("OnCalendar={year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC\n")
    };
    format!(
        "[Unit]\nDescription=Background work ({})\n\n\
         [Timer]\n{}{}AccuracySec=30s\nPersistent=true\n\n\
         [Install]\nWantedBy=timers.target\n",
        app.name,
        calendar(wakeup.at_ms),
        calendar(wakeup.at_ms.saturating_add(wakeup.repeat_ms))
    )
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn launch_agent(app: &App, local: [[i32; 4]; 2]) -> String {
    let times: String = local
        .iter()
        .map(|[month, day, hour, minute]| {
            format!(
                "<dict><key>Month</key><integer>{month}</integer><key>Day</key><integer>{day}</integer><key>Hour</key><integer>{hour}</integer><key>Minute</key><integer>{minute}</integer></dict>"
            )
        })
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>{program}</string><string>{BACKGROUND_FLAG}</string></array>
<key>StartCalendarInterval</key><array>{times}</array>
<key>ProcessType</key><string>Background</string>
<key>RunAtLoad</key><false/>
</dict>
</plist>
"#,
        label = xml(&app.name),
        program = xml(&app.program.to_string_lossy()),
    )
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn scheduled_task(app: &App, wakeup: Wakeup) -> String {
    let (year, month, day, hour, minute, second) = utc(wakeup.at_ms);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>Background work ({name})</Description></RegistrationInfo>
<Triggers><TimeTrigger><Repetition><Interval>PT{repeat}M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition><StartBoundary>{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z</StartBoundary><Enabled>true</Enabled></TimeTrigger></Triggers>
<Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><Enabled>true</Enabled><ExecutionTimeLimit>PT1H</ExecutionTimeLimit></Settings>
<Actions Context="Author"><Exec><Command>{program}</Command><Arguments>{BACKGROUND_FLAG}</Arguments></Exec></Actions>
</Task>
"#,
        name = xml(&app.name),
        program = xml(&app.program.to_string_lossy()),
        repeat = wakeup.repeat_ms / 60_000,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::options::NetworkType;

    #[derive(Default, Clone)]
    struct Recording(Arc<Mutex<Vec<Option<Wakeup>>>>);

    impl Desktop for Recording {
        fn conditions(&self, _: Option<&App>) -> Conditions {
            Conditions {
                connected: true,
                metered: true,
                roaming: false,
                cellular: false,
                charging: false,
                battery_low: false,
                idle: false,
                storage_low: false,
            }
        }

        fn persistence(&self) -> Result<(), BackgroundError> {
            Ok(())
        }

        fn register(&self, _: &App, wakeup: Wakeup, _: bool) -> io::Result<()> {
            held(&self.0).push(Some(wakeup));
            Ok(())
        }

        fn unregister(&self, _: &App, _: bool) -> io::Result<()> {
            held(&self.0).push(None);
            Ok(())
        }
    }

    fn planned(due_ms: u64, persist: bool, headless: bool) -> Planned {
        Planned {
            key: format!("work:{due_ms}"),
            due_ms,
            flex_ms: 0,
            period_ms: None,
            constraints: Constraints::default(),
            persist,
            reboot: false,
            headless,
            alarm: false,
            health: false,
        }
    }

    fn app(name: &str) -> App {
        let root = std::env::temp_dir().join(format!("nsh-bg-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        App::new(PathBuf::from("/opt/My App/app%1 & co"), &root).unwrap()
    }

    #[test]
    fn only_work_that_asked_to_start_the_app_installs_a_timer() {
        let recording = Recording::default();
        let app = app("install");
        let system = DesktopSystem::new(recording.clone(), Some(app.clone()), false);
        system
            .apply(&[planned(5, false, false), planned(6, true, false)])
            .unwrap();
        assert!(held(&recording.0).is_empty());
        assert!(!app.data.join("wakeup").exists());

        let later = now_ms() + 3_600_000;
        system.apply(&[planned(later, true, true)]).unwrap();
        system.apply(&[planned(later, true, true)]).unwrap();
        assert_eq!(
            *held(&recording.0),
            [Some(Wakeup {
                at_ms: later,
                repeat_ms: SHORTEST_REPEAT_MS,
                reboot: false
            })]
        );
        system.remove_all().unwrap();
        system.remove_all().unwrap();
        assert_eq!(held(&recording.0).len(), 2);
        assert_eq!(held(&recording.0)[1], None);
        fs::remove_dir_all(app.data.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn an_overdue_timer_is_registered_a_minute_ahead() {
        let recording = Recording::default();
        let app = app("overdue");
        let system = DesktopSystem::new(recording.clone(), Some(app.clone()), false);
        system.apply(&[planned(5, true, true)]).unwrap();
        assert!(held(&recording.0)[0].unwrap().at_ms >= now_ms() + NOTICE_MS - 5_000);
        fs::remove_dir_all(app.data.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn a_timer_whose_times_have_passed_is_set_again_one_interval_ahead() {
        let recording = Recording::default();
        let app = app("rearm");
        let system = DesktopSystem::new(recording.clone(), Some(app.clone()), false);
        system.apply(&[planned(5, true, true)]).unwrap();
        system.apply(&[planned(5, true, true)]).unwrap();
        assert_eq!(held(&recording.0).len(), 1);

        fs::write(
            app.data.join("wakeup"),
            format!("5 {SHORTEST_REPEAT_MS} false\n1"),
        )
        .unwrap();
        system.apply(&[planned(5, true, true)]).unwrap();
        assert_eq!(held(&recording.0).len(), 2);
        assert!(held(&recording.0)[1].unwrap().at_ms >= now_ms() + SHORTEST_REPEAT_MS - 5_000);
        fs::remove_dir_all(app.data.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn only_one_process_of_an_app_runs_its_saved_work() {
        let app = app("claim");
        let first = DesktopSystem::new(Recording::default(), Some(app.clone()), false);
        let second = DesktopSystem::new(Recording::default(), Some(app.clone()), true);
        assert!(first.claim());
        assert!(first.claim());
        assert!(!second.claim());
        drop(first);
        assert!(second.claim());
        fs::remove_dir_all(app.data.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn constraints_are_judged_on_the_conditions_the_system_reports() {
        let system = DesktopSystem::new(Recording::default(), None, false);
        let unmetered = Constraints {
            required_network_type: Some(NetworkType::Unmetered),
            ..Constraints::default()
        };
        assert_eq!(system.check(&unmetered), Check::Unmet);
        assert_eq!(system.check(&Constraints::default()), Check::Met);
        assert_eq!(
            system.persistence().unwrap_err().kind(),
            ErrorKind::NotAvailable
        );
    }

    #[test]
    fn times_are_written_as_utc_calendar_dates() {
        assert_eq!(utc(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(utc(1_709_164_800_000), (2024, 2, 29, 0, 0, 0));
        assert_eq!(utc(1_798_452_930_000), (2026, 12, 28, 10, 15, 30));
    }

    #[test]
    fn the_system_definitions_start_the_app_with_the_background_flag() {
        let app = app("definitions");
        let wakeup = Wakeup {
            at_ms: 1_798_452_930_000,
            repeat_ms: SHORTEST_REPEAT_MS,
            reboot: true,
        };
        assert!(
            systemd_service(&app)
                .contains("ExecStart=\"/opt/My App/app%%1 & co\" --nsh-background\n")
        );
        let timer = systemd_timer(&app, wakeup);
        assert!(timer.contains("OnCalendar=2026-12-28 10:15:30 UTC\n"));
        assert!(timer.contains("OnCalendar=2026-12-28 10:30:30 UTC\n"));
        assert!(!timer.contains("OnUnitInactiveSec"));
        assert!(timer.contains("WantedBy=timers.target"));

        let plist = launch_agent(&app, [[12, 28, 15, 16], [12, 28, 15, 31]]);
        assert!(plist.contains("<string>/opt/My App/app%1 &amp; co</string>"));
        assert!(plist.contains("<key>Minute</key><integer>16</integer>"));
        assert!(plist.contains("<key>Minute</key><integer>31</integer>"));
        assert!(!plist.contains("<key>StartInterval</key>"));

        let task = scheduled_task(&app, wakeup);
        assert!(task.contains("<StartBoundary>2026-12-28T10:15:30Z</StartBoundary>"));
        assert!(task.contains("<Interval>PT15M</Interval>"));
        assert!(task.contains("<Command>/opt/My App/app%1 &amp; co</Command>"));
    }

    #[test]
    fn an_app_is_named_after_its_program_and_path() {
        let root = Path::new("/data");
        let one = App::new(PathBuf::from("/a/My App"), root).unwrap();
        let other = App::new(PathBuf::from("/b/My App"), root).unwrap();
        assert!(one.name.starts_with("nsh-background-my-app-"));
        assert_ne!(one.name, other.name);
        assert_eq!(one.data, root.join("nsh-background").join(&one.name));
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_fails_is_reported() {
        assert_eq!(run("/bin/sh", &["-c", "echo ok"]).unwrap(), "ok\n");
        assert!(run("/bin/sh", &["-c", "exit 3"]).is_err());
    }
}
