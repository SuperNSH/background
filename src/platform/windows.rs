use std::{
    ffi::OsStr,
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows_sys::Win32::{
    NetworkManagement::IpHelper::{GetBestInterface, GetIfEntry2, MIB_IF_ROW2},
    Networking::WinSock::{
        NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityCostHintFixed,
        NetworkConnectivityCostHintVariable, NetworkConnectivityLevelHintConstrainedInternetAccess,
        NetworkConnectivityLevelHintInternetAccess,
    },
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
        SystemInformation::GetTickCount,
    },
    UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
};

use super::desktop::{self, App, Desktop, Wakeup};
use crate::{
    error::BackgroundError,
    local::LocalBackend,
    system::{Conditions, low_storage},
};

const IDLE_MS: u32 = 5 * 60_000;
const IF_TYPE_WWANPP: u32 = 243;
const IF_TYPE_WWANPP2: u32 = 244;

type ConnectivityHint = unsafe extern "system" fn(*mut NL_NETWORK_CONNECTIVITY_HINT) -> u32;

pub(crate) struct TaskScheduler;

pub(crate) fn backend() -> LocalBackend {
    let app = std::env::current_exe()
        .ok()
        .zip(std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .and_then(|(program, data)| App::new(program, &data));
    desktop::backend(TaskScheduler, app, boot_id())
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn boot_id() -> String {
    let key = wide(
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters",
    );
    let name = wide("BootId");
    let mut value = 0_u32;
    let mut size = 4_u32;
    // SAFETY: the names are NUL-terminated and size is the length of value.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            std::ptr::from_mut(&mut value).cast(),
            &mut size,
        )
    };
    if status == 0 {
        value.to_string()
    } else {
        String::new()
    }
}

fn schtasks(arguments: &[&str]) -> io::Result<String> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    desktop::run(
        PathBuf::from(root).join(r"System32\schtasks.exe"),
        arguments,
    )
}

impl Desktop for TaskScheduler {
    fn conditions(&self, app: Option<&App>) -> Conditions {
        let (charging, battery_low) = power();
        let (connected, metered, roaming) = network(connectivity_hint());
        Conditions {
            connected,
            metered,
            roaming,
            cellular: cellular(),
            charging,
            battery_low,
            idle: idle(),
            storage_low: app.is_some_and(|app| storage_low(&app.data)),
        }
    }

    fn persistence(&self) -> Result<(), BackgroundError> {
        Ok(())
    }

    fn register(&self, app: &App, wakeup: Wakeup, _: bool) -> io::Result<()> {
        let definition = app.data.join("task.xml");
        let bytes: Vec<u8> = [0xfeff_u16]
            .into_iter()
            .chain(desktop::scheduled_task(app, wakeup).encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(&definition, bytes)?;
        schtasks(&[
            "/Create",
            "/TN",
            &app.name,
            "/XML",
            &definition.to_string_lossy(),
            "/F",
        ])?;
        Ok(())
    }

    fn unregister(&self, app: &App, _: bool) -> io::Result<()> {
        if let Err(error) = schtasks(&["/Delete", "/TN", &app.name, "/F"])
            && schtasks(&["/Query", "/TN", &app.name]).is_ok()
        {
            return Err(error);
        }
        match fs::remove_file(app.data.join("task.xml")) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

fn power() -> (bool, bool) {
    let mut status = SYSTEM_POWER_STATUS {
        ACLineStatus: 255,
        BatteryFlag: 255,
        BatteryLifePercent: 255,
        SystemStatusFlag: 0,
        BatteryLifeTime: 0,
        BatteryFullLifeTime: 0,
    };
    // SAFETY: the struct is valid for writes.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return (true, false);
    }
    let no_battery = status.BatteryFlag != 255 && status.BatteryFlag & 128 != 0;
    let charging = no_battery || status.ACLineStatus == 1;
    (charging, !charging && status.BatteryLifePercent <= 15)
}

fn connectivity_hint() -> Option<ConnectivityHint> {
    let library = wide("iphlpapi.dll");
    // SAFETY: the name is NUL-terminated.
    let module = unsafe { GetModuleHandleW(library.as_ptr()) };
    if module.is_null() {
        return None;
    }
    // why: Windows before 10 2004 lacks this export, and importing it would stop the app from loading.
    // SAFETY: the module is loaded and the name is NUL-terminated.
    let found = unsafe { GetProcAddress(module, c"GetNetworkConnectivityHint".as_ptr().cast()) }?;
    // SAFETY: the export of this name has this signature.
    Some(unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, ConnectivityHint>(found)
    })
}

fn network(read: Option<ConnectivityHint>) -> (bool, bool, bool) {
    let Some(read) = read else {
        return (best_interface().is_some(), false, false);
    };
    // SAFETY: the struct holds only integers and booleans, for which zero is valid.
    let mut hint: NL_NETWORK_CONNECTIVITY_HINT = unsafe { std::mem::zeroed() };
    // SAFETY: the struct is valid for writes.
    if unsafe { read(&mut hint) } != 0 {
        return (false, false, false);
    }
    let connected = hint.ConnectivityLevel == NetworkConnectivityLevelHintInternetAccess
        || hint.ConnectivityLevel == NetworkConnectivityLevelHintConstrainedInternetAccess;
    let metered = hint.ConnectivityCost == NetworkConnectivityCostHintFixed
        || hint.ConnectivityCost == NetworkConnectivityCostHintVariable;
    (connected, metered, hint.Roaming)
}

fn best_interface() -> Option<u32> {
    let destination = u32::from_ne_bytes([8, 8, 8, 8]);
    let mut index = 0_u32;
    // SAFETY: index is valid for writes; only the routing table is read.
    (unsafe { GetBestInterface(destination, &mut index) } == 0).then_some(index)
}

fn cellular() -> bool {
    let Some(index) = best_interface() else {
        return false;
    };
    // SAFETY: zero is a valid value of every field of the row.
    let mut row: MIB_IF_ROW2 = unsafe { std::mem::zeroed() };
    row.InterfaceIndex = index;
    // SAFETY: the row names an interface and is valid for writes.
    let found = unsafe { GetIfEntry2(&mut row) } == 0;
    found && matches!(row.Type, IF_TYPE_WWANPP | IF_TYPE_WWANPP2)
}

fn idle() -> bool {
    let mut last = LASTINPUTINFO {
        cbSize: 8,
        dwTime: 0,
    };
    // SAFETY: cbSize states the size of the struct.
    let read = unsafe { GetLastInputInfo(&mut last) } != 0;
    // SAFETY: GetTickCount has no preconditions.
    read && unsafe { GetTickCount() }.wrapping_sub(last.dwTime) >= IDLE_MS
}

fn storage_low(data: &Path) -> bool {
    let Some(existing) = data.ancestors().find(|path| path.exists()) else {
        return false;
    };
    let path = wide(existing);
    let (mut free, mut total) = (0_u64, 0_u64);
    // SAFETY: the path is NUL-terminated and both counters are valid for writes.
    let read =
        unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) }
            != 0;
    read && low_storage(free, total)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn the_system_answers_with_a_boot_number_and_conditions() {
        assert!(!boot_id().is_empty());
        let conditions = TaskScheduler.conditions(None);
        assert!(conditions.connected || !conditions.metered);
    }

    fn number<const N: usize>(image: &[u8], at: usize) -> usize {
        let mut bytes = [0_u8; 8];
        bytes[..N].copy_from_slice(&image[at..at + N]);
        u64::from_le_bytes(bytes) as usize
    }

    fn imported_names() -> Vec<String> {
        let image = fs::read(std::env::current_exe().unwrap()).unwrap();
        let header = number::<4>(&image, 0x3c);
        let optional = header + 24;
        assert_eq!(number::<2>(&image, optional), 0x20b, "a 64-bit program");
        let table = optional + number::<2>(&image, header + 20);
        let sections = number::<2>(&image, header + 6);
        let offset = |address: usize| {
            (0..sections)
                .map(|index| table + index * 40)
                .find_map(|section| {
                    let start = number::<4>(&image, section + 12);
                    let size = number::<4>(&image, section + 16);
                    (start..start + size)
                        .contains(&address)
                        .then(|| address - start + number::<4>(&image, section + 20))
                })
                .unwrap()
        };
        let mut names = Vec::new();
        let mut descriptor = offset(number::<4>(&image, optional + 120));
        while number::<4>(&image, descriptor + 12) != 0 {
            let mut thunk = match number::<4>(&image, descriptor) {
                0 => offset(number::<4>(&image, descriptor + 16)),
                lookup => offset(lookup),
            };
            loop {
                let entry = number::<8>(&image, thunk);
                if entry == 0 {
                    break;
                }
                if entry >> 63 == 0 {
                    let name = std::ffi::CStr::from_bytes_until_nul(&image[offset(entry) + 2..]);
                    names.push(name.unwrap().to_string_lossy().into_owned());
                }
                thunk += 8;
            }
            descriptor += 20;
        }
        names
    }

    #[test]
    fn the_program_loads_on_windows_before_2004() {
        TaskScheduler.conditions(None);
        let names = imported_names();
        assert!(names.iter().any(|name| name == "GetBestInterface"));
        assert!(
            !names
                .iter()
                .any(|name| name == "GetNetworkConnectivityHint")
        );
    }

    #[test]
    fn the_network_is_read_with_and_without_the_newer_call() {
        assert!(connectivity_hint().is_some());
        let (connected, metered, roaming) = network(None);
        assert_eq!(connected, best_interface().is_some());
        assert!(!metered && !roaming);
    }

    #[test]
    #[ignore = "installs a real scheduled task; CI runs it"]
    fn a_real_scheduled_task_is_created_and_removed() {
        let root = std::env::temp_dir().join(format!("nsh-bg-task-{}", std::process::id()));
        let app = App::new(std::env::current_exe().unwrap(), &root).unwrap();
        fs::create_dir_all(&app.data).unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let wakeup = Wakeup {
            at_ms: crate::job::millis(now) + 3_600_000,
            repeat_ms: 900_000,
            reboot: false,
        };
        TaskScheduler.register(&app, wakeup, false).unwrap();
        let stored = schtasks(&["/Query", "/TN", &app.name, "/XML"]).unwrap();
        assert!(stored.contains("--nsh-background"));
        TaskScheduler.unregister(&app, false).unwrap();
        TaskScheduler.unregister(&app, false).unwrap();
        assert!(schtasks(&["/Query", "/TN", &app.name]).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
