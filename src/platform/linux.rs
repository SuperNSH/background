use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::desktop::{self, App, Desktop, Wakeup};
use crate::{
    error::{BackgroundError, ErrorKind},
    local::LocalBackend,
    system::{Conditions, storage_low_at},
};

pub(crate) struct Systemd {
    units: Option<PathBuf>,
}

fn directory(variable: &str, under_home: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(under_home)))
}

pub(crate) fn backend() -> LocalBackend {
    let program = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok());
    let app = program
        .zip(directory("XDG_DATA_HOME", ".local/share"))
        .and_then(|(program, data)| App::new(program, &data));
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|id| id.trim().to_owned())
        .unwrap_or_default();
    let units = directory("XDG_CONFIG_HOME", ".config").map(|config| config.join("systemd/user"));
    desktop::backend(Systemd { units }, app, boot)
}

fn systemctl(arguments: &[&str]) -> io::Result<String> {
    let mut all = vec!["--user"];
    all.extend_from_slice(arguments);
    desktop::run("systemctl", &all)
}

impl Systemd {
    fn units(&self) -> io::Result<&Path> {
        self.units
            .as_deref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

impl Desktop for Systemd {
    fn conditions(&self, app: Option<&App>) -> Conditions {
        let root = Path::new("/");
        let (charging, battery_low) = power(&root.join("sys/class/power_supply"));
        let interface = default_interface(root);
        let cellular = interface
            .as_deref()
            .is_some_and(|name| cellular(root, name));
        Conditions {
            connected: interface.is_some(),
            metered: metered(),
            roaming: cellular,
            cellular,
            charging,
            battery_low,
            idle: idle(),
            storage_low: storage_low_at(app.map_or(root, |app| app.data.as_path())),
        }
    }

    fn persistence(&self) -> Result<(), BackgroundError> {
        let usable = self.units.is_some()
            && Path::new("/run/systemd/system").exists()
            && !Path::new("/.flatpak-info").exists()
            && std::env::var_os("SNAP").is_none()
            && systemctl(&["show-environment"]).is_ok();
        if usable {
            Ok(())
        } else {
            Err(BackgroundError::new(ErrorKind::NotAvailable))
        }
    }

    fn register(&self, app: &App, wakeup: Wakeup, _: bool) -> io::Result<()> {
        let units = self.units()?;
        fs::create_dir_all(units)?;
        let timer = format!("{}.timer", app.name);
        fs::write(
            units.join(format!("{}.service", app.name)),
            desktop::systemd_service(app),
        )?;
        fs::write(units.join(&timer), desktop::systemd_timer(app, wakeup))?;
        systemctl(&["daemon-reload"])?;
        let kept = if wakeup.reboot { "enable" } else { "disable" };
        systemctl(&[kept, &timer])?;
        systemctl(&["restart", &timer])?;
        Ok(())
    }

    fn unregister(&self, app: &App, _: bool) -> io::Result<()> {
        let units = self.units()?;
        let timer = format!("{}.timer", app.name);
        if units.join(&timer).exists() {
            systemctl(&["disable", "--now", &timer])?;
        }
        remove(&units.join(&timer))?;
        remove(&units.join(format!("{}.service", app.name)))?;
        systemctl(&["daemon-reload"])?;
        Ok(())
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

fn power(supplies: &Path) -> (bool, bool) {
    let mut battery = None;
    let mut mains = false;
    for supply in fs::read_dir(supplies).into_iter().flatten().flatten() {
        let supply = supply.path();
        if read(&supply.join("scope")) == "Device" {
            continue;
        }
        if read(&supply.join("type")) == "Battery" {
            let status = read(&supply.join("status"));
            let level = read(&supply.join("capacity")).parse::<u8>().ok();
            battery = Some((status == "Charging" || status == "Full", level));
        } else {
            mains |= read(&supply.join("online")) == "1";
        }
    }
    match battery {
        None => (true, false),
        Some((charging, level)) => {
            let charging = charging || mains;
            (
                charging,
                !charging && level.is_some_and(|level| level <= 15),
            )
        }
    }
}

fn default_interface(root: &Path) -> Option<String> {
    let ipv4 = read(&root.join("proc/net/route"));
    let found = ipv4.lines().skip(1).find_map(|line| {
        let mut fields = line.split_whitespace();
        let (name, destination) = (fields.next()?, fields.next()?);
        (destination == "00000000" && name != "lo").then(|| name.to_owned())
    });
    found.or_else(|| {
        let ipv6 = read(&root.join("proc/net/ipv6_route"));
        ipv6.lines().find_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let name = *fields.get(9)?;
            (fields[0].bytes().all(|b| b == b'0') && fields[1] == "00" && name != "lo")
                .then(|| name.to_owned())
        })
    })
}

fn cellular(root: &Path, interface: &str) -> bool {
    interface.starts_with("ww")
        || interface.starts_with("ppp")
        || read(&root.join("sys/class/net").join(interface).join("uevent")).contains("DEVTYPE=wwan")
}

fn metered() -> bool {
    let answer = desktop::run(
        "busctl",
        &[
            "get-property",
            "org.freedesktop.NetworkManager",
            "/org/freedesktop/NetworkManager",
            "org.freedesktop.NetworkManager",
            "Metered",
        ],
    );
    answer.is_ok_and(|answer| matches!(answer.trim(), "u 1" | "u 3"))
}

fn idle() -> bool {
    // SAFETY: getuid has no preconditions.
    let user = unsafe { libc::getuid() }.to_string();
    desktop::run(
        "loginctl",
        &["show-user", &user, "--property=IdleHint", "--value"],
    )
    .is_ok_and(|answer| answer.trim() == "yes")
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nsh-bg-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn power_and_network_are_read_from_the_kernel_files() {
        let root = scratch("kernel");
        let supplies = root.join("sys/class/power_supply");
        assert_eq!(power(&supplies), (true, false));
        put(&root, "sys/class/power_supply/BAT0/type", "Battery\n");
        put(&root, "sys/class/power_supply/BAT0/status", "Discharging\n");
        put(&root, "sys/class/power_supply/BAT0/capacity", "9\n");
        put(&root, "sys/class/power_supply/AC/type", "Mains\n");
        put(&root, "sys/class/power_supply/AC/online", "0\n");
        assert_eq!(power(&supplies), (false, true));
        put(&root, "sys/class/power_supply/AC/online", "1\n");
        assert_eq!(power(&supplies), (true, false));

        assert_eq!(default_interface(&root), None);
        put(
            &root,
            "proc/net/route",
            "Iface\tDestination\tGateway\nwwan0\t0000A8C0\t0\nwwan0\t00000000\t1\n",
        );
        assert_eq!(default_interface(&root).as_deref(), Some("wwan0"));
        assert!(cellular(&root, "wwan0"));
        assert!(!cellular(&root, "eth0"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "installs a real systemd user timer; CI runs it"]
    fn a_real_systemd_timer_starts_the_program_and_is_removed() {
        let root = scratch("systemd");
        let fired = root.join("fired");
        let program = root.join("fire.sh");
        fs::write(
            &program,
            format!("#!/bin/sh\necho \"$1\" > '{}'\n", fired.display()),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let app = App::new(program, &root).unwrap();
        let units = directory("XDG_CONFIG_HOME", ".config")
            .unwrap()
            .join("systemd/user");
        let systemd = Systemd {
            units: Some(units.clone()),
        };
        systemd.persistence().unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let wakeup = Wakeup {
            at_ms: crate::job::millis(now) + 20_000,
            repeat_ms: 900_000,
            reboot: false,
        };
        systemd.register(&app, wakeup, false).unwrap();
        let started = Instant::now();
        while !fired.exists() && started.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_secs(1));
        }
        systemd.unregister(&app, false).unwrap();
        assert_eq!(fs::read_to_string(&fired).unwrap(), "--nsh-background\n");
        assert!(!units.join(format!("{}.timer", app.name)).exists());
        assert!(systemctl(&["is-active", &format!("{}.timer", app.name)]).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
