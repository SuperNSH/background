use std::{
    panic::catch_unwind,
    sync::{Mutex, PoisonError},
};

static HOOKS: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

pub fn add(hook: fn()) {
    HOOKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(hook);
}

#[cfg_attr(
    not(any(target_os = "android", target_os = "ios", test)),
    allow(dead_code)
)]
pub(crate) fn run() {
    let hooks = std::mem::take(&mut *HOOKS.lock().unwrap_or_else(PoisonError::into_inner));
    for hook in hooks {
        if catch_unwind(hook).is_err() {
            log::error!("nsh-background: the headless setup panicked");
        }
    }
}

#[macro_export]
macro_rules! headless {
    ($setup:path) => {
        const _: () = {
            extern "C" fn register() {
                $crate::__add_headless($setup);
            }
            #[used]
            #[cfg_attr(target_os = "android", unsafe(link_section = ".init_array"))]
            #[cfg_attr(target_os = "ios", unsafe(link_section = "__DATA,__mod_init_func"))]
            static REGISTER: extern "C" fn() = register;
        };
    };
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static RAN: AtomicUsize = AtomicUsize::new(0);

    fn setup() {
        RAN.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn a_headless_setup_runs_once_however_often_the_system_wakes_the_app() {
        super::add(setup);
        super::run();
        super::run();
        assert_eq!(RAN.load(Ordering::SeqCst), 1);
    }
}
