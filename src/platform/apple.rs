use std::{
    ffi::c_void,
    sync::{Condvar, Mutex, Once, PoisonError},
    time::Duration,
};

use block2::{Block, RcBlock};

const SATISFIED: i32 = 1;
const CELLULAR: i32 = 2;
const FIRST_ANSWER: Duration = Duration::from_millis(500);

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
    fn nw_path_monitor_set_update_handler(
        monitor: *mut c_void,
        handler: &Block<dyn Fn(*mut c_void)>,
    );
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_get_status(path: *mut c_void) -> i32;
    fn nw_path_is_expensive(path: *mut c_void) -> bool;
    fn nw_path_uses_interface_type(path: *mut c_void, kind: i32) -> bool;
}

unsafe extern "C" {
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Network {
    pub connected: bool,
    pub metered: bool,
    pub cellular: bool,
}

pub(crate) fn network() -> Network {
    static LATEST: Mutex<Option<Network>> = Mutex::new(None);
    static CHANGED: Condvar = Condvar::new();
    static START: Once = Once::new();
    START.call_once(|| {
        let handler = RcBlock::new(|path: *mut c_void| {
            // SAFETY: the monitor passes a valid path for the length of this call.
            let network = unsafe {
                Network {
                    connected: nw_path_get_status(path) == SATISFIED,
                    metered: nw_path_is_expensive(path),
                    cellular: nw_path_uses_interface_type(path, CELLULAR),
                }
            };
            *LATEST.lock().unwrap_or_else(PoisonError::into_inner) = Some(network);
            CHANGED.notify_all();
        });
        // SAFETY: the monitor is configured before it starts, copies the block
        // and is kept for the life of the process.
        unsafe {
            let monitor = nw_path_monitor_create();
            nw_path_monitor_set_queue(monitor, dispatch_get_global_queue(0, 0));
            nw_path_monitor_set_update_handler(monitor, &handler);
            nw_path_monitor_start(monitor);
        }
    });
    let latest = LATEST.lock().unwrap_or_else(PoisonError::into_inner);
    let (latest, _) = CHANGED
        .wait_timeout_while(latest, FIRST_ANSWER, |latest| latest.is_none())
        .unwrap_or_else(PoisonError::into_inner);
    latest.unwrap_or_default()
}

pub(crate) fn boot_id() -> String {
    let mut buffer = [0_u8; 64];
    let mut size = buffer.len();
    // SAFETY: the name is NUL-terminated and size is the length of the buffer.
    let status = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return String::new();
    }
    String::from_utf8_lossy(&buffer[..size.min(buffer.len())])
        .trim_end_matches('\0')
        .to_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_system_answers_with_a_boot_session_and_a_network_path() {
        assert_eq!(super::boot_id().len(), 36);
        assert_eq!(super::boot_id(), super::boot_id());
        let network = super::network();
        assert!(network.connected || !network.cellular);
    }
}
