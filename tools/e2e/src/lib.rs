use std::time::Duration;

use nsh_background::{
    BackgroundFetch, Constraints, FetchConfig, ForegroundOptions, OneOffOptions, TaskConfig,
    TaskResult, Workmanager,
};
use nsh_base::theme;
use nsh_core::element::desktop::window;
use nsh_core::prelude::*;

#[native_module("background-e2e/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

nsh_background::headless!(headless);

fn headless() {
    log::info!("E2E headless setup");
    take_work();
}

fn take_work() {
    let executed = Workmanager::new().execute(|event| {
        if event.task_id == "quiet" {
            let stopped = BackgroundFetch::new().stop_foreground();
            log::info!("E2E stop {stopped:?}");
        }
        log::info!("E2E ran {}", event.task_id);
        TaskResult::Success
    });
    log::info!("E2E execute {executed:?}");
}

fn queue(task: &str, options: OneOffOptions) {
    let queued = Workmanager::new().register_one_off_task(&format!("e2e-{task}"), task, options);
    log::info!("E2E {task} {queued:?}");
}

fn after(seconds: u64) -> OneOffOptions {
    OneOffOptions {
        initial_delay: Some(Duration::from_secs(seconds)),
        ..OneOffOptions::default()
    }
}

fn start() {
    take_work();
    let constraints = Constraints {
        requires_storage_not_low: true,
        ..Constraints::default()
    };
    queue(
        "now",
        OneOffOptions {
            constraints: Some(constraints),
            ..after(3)
        },
    );
    queue("quiet", after(20));
    queue(
        "later",
        OneOffOptions {
            stop_on_terminate: Some(false),
            ..after(120)
        },
    );
    let fetch = BackgroundFetch::new();
    let configured = fetch.configure(FetchConfig::default(), |_| {});
    log::info!("E2E configure {configured:?}");
    let alarm = fetch.schedule_task(TaskConfig {
        task_id: "alarm".to_owned(),
        delay: Duration::from_secs(600),
        force_alarm_manager: true,
        ..TaskConfig::default()
    });
    log::info!("E2E alarm {alarm:?}");
    let notice = ForegroundOptions {
        title: "e2e".to_owned(),
        ..ForegroundOptions::default()
    };
    let started = fetch.start_foreground(notice);
    log::info!("E2E foreground {started:?}");
}

#[component]
pub fn App() -> impl IntoElement {
    start();
    window().id("main").content(|| {
        view()
            .flex_1()
            .items_center()
            .justify_center()
            .bg(move || theme().background)
            .text_color(move || theme().foreground)
            .child(text("nsh-background e2e"))
    })
}
