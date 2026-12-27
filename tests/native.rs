#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

use std::{sync::mpsc, time::Duration};

use nsh_background::{
    BackgroundFetch, FetchConfig, OneOffOptions, Status, TaskConfig, TaskResult, WorkState,
    Workmanager,
};

const WAIT: Duration = Duration::from_secs(10);
const SOON: Duration = Duration::from_millis(50);

#[test]
fn the_platform_backend_runs_real_timers_from_plain_code() {
    let fetch = BackgroundFetch::new();
    assert_eq!(fetch.status(), Ok(Status::Available));
    assert!(!fetch.launched_in_background());

    let (sent, ran) = mpsc::channel();
    let events = sent.clone();
    fetch
        .configure(FetchConfig::default(), move |event| {
            let _ = events.send(event.task_id);
        })
        .unwrap();
    fetch
        .schedule_task(TaskConfig {
            task_id: "soon".to_owned(),
            delay: SOON,
            ..TaskConfig::default()
        })
        .unwrap();
    assert_eq!(ran.recv_timeout(WAIT).unwrap(), "soon");
    fetch.finish("soon").unwrap();

    let work = Workmanager::new();
    work.execute(move |event| {
        let _ = sent.send(event.task_id);
        TaskResult::Success
    })
    .unwrap();
    work.register_one_off_task(
        "native-work",
        "work",
        OneOffOptions {
            initial_delay: Some(SOON),
            ..OneOffOptions::default()
        },
    )
    .unwrap();
    assert_eq!(ran.recv_timeout(WAIT).unwrap(), "work");
    let state = || work.get_work_info("native-work").unwrap().unwrap().state;
    let started = std::time::Instant::now();
    while state() == WorkState::Running && started.elapsed() < WAIT {
        std::thread::sleep(SOON);
    }
    assert_eq!(state(), WorkState::Succeeded);
}
