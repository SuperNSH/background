use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use nsh_background::{BackgroundFetch, OneOffOptions, TaskResult, Workmanager};
use nsh_base::theme;
use nsh_core::element::desktop::window;
use nsh_core::prelude::*;

#[native_module("rust-app/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

nsh_background::headless!(headless);

fn headless() {
    let executed = Workmanager::new().execute(|_| TaskResult::Success);
    if let Err(error) = executed {
        log::error!("cannot take background work: {error}");
    }
}

#[component]
pub fn App() -> impl IntoElement {
    window()
        .id("main")
        .content(|| screen(BackgroundFetch::new(), Workmanager::new()))
}

pub fn screen(fetch: BackgroundFetch, work: Workmanager) -> impl IntoElement {
    let status = signal("idle".to_owned());
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let queue = {
        let work = work.clone();
        let events = Arc::clone(&events);
        move || {
            let sink = Arc::clone(&events);
            let handler = move |event: nsh_background::TaskEvent| {
                sink.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(format!("{} ran", event.task_id));
                TaskResult::Success
            };
            if let Err(error) = work.execute(handler) {
                status.set(error.code().to_owned());
                return;
            }
            let options = OneOffOptions {
                initial_delay: Some(Duration::from_secs(2)),
                ..OneOffOptions::default()
            };
            match work.register_one_off_task("demo-work", "demo-task", options) {
                Ok(()) => status.set("queued demo-work; check in a moment".to_owned()),
                Err(error) => status.set(error.code().to_owned()),
            }
        }
    };

    let check = {
        let events = Arc::clone(&events);
        move || {
            let last = events.lock().unwrap_or_else(PoisonError::into_inner).pop();
            status.set(last.unwrap_or_else(|| "no event yet".to_owned()));
        }
    };

    let stop = move || match fetch.stop(None) {
        Ok(_) => status.set("stopped".to_owned()),
        Err(error) => status.set(error.code().to_owned()),
    };

    view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_6()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(text("nsh-background"))
        .child(text(move || status.get()))
        .child(
            view()
                .test_id("queue")
                .role(AccessibilityRole::Button)
                .label("Queue a task")
                .on_press(queue)
                .child(text("Queue a task")),
        )
        .child(
            view()
                .test_id("check")
                .role(AccessibilityRole::Button)
                .label("Check for events")
                .on_press(check)
                .child(text("Check for events")),
        )
        .child(
            view()
                .test_id("stop")
                .role(AccessibilityRole::Button)
                .label("Stop")
                .on_press(stop)
                .child(text("Stop")),
        )
}
