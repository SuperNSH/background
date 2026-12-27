use std::{
    fs, io,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Mutex, PoisonError},
};

use super::{
    apple,
    desktop::{self, App, Desktop, Wakeup},
};
use crate::{
    error::{BackgroundError, ErrorKind},
    local::LocalBackend,
    system::{Conditions, storage_low_at},
};

const IDLE_SECONDS: f64 = 5.0 * 60.0;
const LAUNCHCTL: &str = "/bin/launchctl";

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
}

pub(crate) struct Launchd {
    agents: Option<PathBuf>,
    reload_at_exit: Mutex<Option<String>>,
}

impl Launchd {
    fn new(agents: Option<PathBuf>) -> Self {
        Self {
            agents,
            reload_at_exit: Mutex::new(None),
        }
    }

    fn plist(&self, app: &App) -> io::Result<PathBuf> {
        self.agents
            .as_ref()
            .map(|agents| agents.join(format!("{}.plist", app.name)))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))
    }
}

pub(crate) fn backend() -> LocalBackend {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let app = std::env::current_exe()
        .ok()
        .zip(home.as_ref())
        .and_then(|(program, home)| App::new(program, &home.join("Library/Application Support")));
    let agents = home.map(|home| home.join("Library/LaunchAgents"));
    desktop::backend(Launchd::new(agents), app, apple::boot_id())
}

fn domain() -> String {
    // SAFETY: getuid has no preconditions.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn local_time(ms: u64) -> io::Result<[i32; 4]> {
    let seconds = libc::time_t::try_from(ms.div_ceil(60_000) * 60).map_err(io::Error::other)?;
    let mut parts = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: both pointers are valid for the length of the call.
    if unsafe { libc::localtime_r(&seconds, parts.as_mut_ptr()) }.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: localtime_r succeeded, so it filled the struct.
    let parts = unsafe { parts.assume_init() };
    Ok([parts.tm_mon + 1, parts.tm_mday, parts.tm_hour, parts.tm_min])
}

impl Desktop for Launchd {
    fn conditions(&self, app: Option<&App>) -> Conditions {
        let network = apple::network();
        let (charging, battery_low) = desktop::run("/usr/bin/pmset", &["-g", "batt"])
            .map_or((true, false), |report| power(&report));
        // SAFETY: reads a counter; -1 asks about any input event.
        let quiet = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
        Conditions {
            connected: network.connected,
            metered: network.metered,
            roaming: network.cellular,
            cellular: network.cellular,
            charging,
            battery_low,
            idle: quiet >= IDLE_SECONDS,
            storage_low: app.is_some_and(|app| storage_low_at(&app.data)),
        }
    }

    fn persistence(&self) -> Result<(), BackgroundError> {
        let sandboxed = std::env::var_os("APP_SANDBOX_CONTAINER_ID").is_some();
        if self.agents.is_some() && !sandboxed {
            Ok(())
        } else {
            Err(BackgroundError::new(ErrorKind::NotAvailable))
        }
    }

    fn register(&self, app: &App, wakeup: Wakeup, background: bool) -> io::Result<()> {
        let plist = self.plist(app)?;
        let again = wakeup.at_ms.saturating_add(wakeup.repeat_ms);
        let times = [local_time(wakeup.at_ms)?, local_time(again)?];
        let agent = desktop::launch_agent(app, times);
        if let Some(agents) = &self.agents {
            fs::create_dir_all(agents)?;
        }
        fs::write(&plist, agent)?;
        let domain = domain();
        let service = format!("{domain}/{}", app.name);
        let path = plist.to_string_lossy();
        if background {
            // why: bootout kills the job it unloads, so a process launchd started reloads as it exits.
            let script = format!(
                "sleep 1; {LAUNCHCTL} bootout {}; {LAUNCHCTL} bootstrap {domain} {}",
                quoted(&service),
                quoted(&path)
            );
            *self
                .reload_at_exit
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(script);
            return Ok(());
        }
        let _ = desktop::run(LAUNCHCTL, &["bootout", &service]);
        desktop::run(LAUNCHCTL, &["bootstrap", &domain, &path])?;
        Ok(())
    }

    fn unregister(&self, app: &App, background: bool) -> io::Result<()> {
        let plist = self.plist(app)?;
        match fs::remove_file(plist) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let service = format!("{}/{}", domain(), app.name);
        if background {
            let script = format!("sleep 1; {LAUNCHCTL} bootout {}", quoted(&service));
            *self
                .reload_at_exit
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(script);
            return Ok(());
        }
        let _ = desktop::run(LAUNCHCTL, &["bootout", &service]);
        Ok(())
    }

    fn before_exit(&self) {
        let script = self
            .reload_at_exit
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(script) = script {
            let spawned = Command::new("/bin/sh")
                .args(["-c", &script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn();
            if let Err(error) = spawned {
                log::error!("nsh-background: the launch agent was not reloaded: {error}");
            }
        }
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn power(report: &str) -> (bool, bool) {
    let Some(battery) = report.lines().find(|line| line.contains("InternalBattery")) else {
        return (true, false);
    };
    let charging = report.contains("'AC Power'");
    let level = battery
        .split(|c: char| c.is_whitespace() || c == ';')
        .find_map(|word| word.strip_suffix('%')?.parse::<u8>().ok());
    (
        charging,
        !charging && level.is_some_and(|level| level <= 15),
    )
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    use super::*;

    #[test]
    fn pmset_reports_are_read() {
        let discharging = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t9%; discharging; 0:20 remaining present: true\n";
        assert_eq!(power(discharging), (false, true));
        let plugged = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t9%; charging; 1:00 remaining present: true\n";
        assert_eq!(power(plugged), (true, false));
        assert_eq!(power("Now drawing from 'AC Power'\n"), (true, false));
        assert_eq!(quoted("a'b"), "'a'\\''b'");
    }

    #[test]
    #[ignore = "installs a real launch agent; CI runs it"]
    fn a_real_launch_agent_starts_the_program_and_is_removed() {
        let root = std::env::temp_dir().join(format!("nsh-bg-launchd-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let fired = root.join("fired");
        let program = root.join("fire.sh");
        fs::write(
            &program,
            format!("#!/bin/sh\necho \"$1\" > '{}'\n", fired.display()),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let app = App::new(program, &root).unwrap();
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let launchd = Launchd::new(Some(home.join("Library/LaunchAgents")));
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let wakeup = Wakeup {
            at_ms: crate::job::millis(now) + 20_000,
            repeat_ms: 900_000,
            reboot: false,
        };
        launchd.register(&app, wakeup, false).unwrap();
        let started = Instant::now();
        while !fired.exists() && started.elapsed() < Duration::from_secs(150) {
            std::thread::sleep(Duration::from_secs(1));
        }
        launchd.unregister(&app, false).unwrap();
        assert_eq!(fs::read_to_string(&fired).unwrap(), "--nsh-background\n");
        assert!(!launchd.plist(&app).unwrap().exists());
        let service = format!("{}/{}", domain(), app.name);
        assert!(desktop::run(LAUNCHCTL, &["print", &service]).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
