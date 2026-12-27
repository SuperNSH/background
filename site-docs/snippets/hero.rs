use nsh_background::{BackgroundError, BackgroundFetch, FetchConfig};
use nsh_core::prelude::*;

pub fn start_refresh(refresh: impl Fn() + Send + Sync + 'static) {
    spawn(async move {
        if let Err(error) = start(refresh) {
            eprintln!("{}", error.code());
        }
    });
}

fn start(refresh: impl Fn() + Send + Sync + 'static) -> Result<(), BackgroundError> {
    let background = BackgroundFetch::new();
    background.configure(FetchConfig::default(), move |event| {
        refresh();
        let _ = BackgroundFetch::new().finish(&event.task_id);
    })?;
    background.start()?;
    Ok(())
}
