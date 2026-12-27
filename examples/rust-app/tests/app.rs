use std::sync::OnceLock;
use std::time::SystemTime;

use nsh_background::{BackgroundFetch, FakeBackend, Input, TaskEvent, TaskResult, Workmanager};
use nsh_core::prelude::*;
use nsh_engine::{Clock, EngineConfig, Root};
use nsh_testing::Headless;

static FAKE: OnceLock<FakeBackend> = OnceLock::new();

fn fake() -> FakeBackend {
    FAKE.get_or_init(FakeBackend::new).clone()
}

#[component]
pub fn TestApp() -> impl IntoElement {
    rust_app::screen(
        BackgroundFetch::with_backend(fake()),
        Workmanager::with_backend(fake()),
    )
}

#[test]
fn queues_a_task_and_shows_the_event() -> Result<(), String> {
    let backend = fake();
    let config = EngineConfig {
        clock: Clock::manual(SystemTime::UNIX_EPOCH),
        ..EngineConfig::new(Root::of::<TestApp>())
    };
    let mut app = Headless::start(config).map_err(|e| format!("the engine did not start: {e}"))?;
    app.wait_for("idle")?;

    app.press("id:queue").map_err(|e| e.to_string())?;
    app.wait_for("queued demo-work; check in a moment")?;
    assert_eq!(backend.registers(), 1);

    let ran = backend.emit_work(TaskEvent {
        task_id: "demo-work".to_owned(),
        timed_out: false,
        input: Input::new(),
    });
    assert_eq!(ran, Some(TaskResult::Success));
    app.press("id:check").map_err(|e| e.to_string())?;
    app.wait_for("demo-work ran")?;

    app.press("id:stop").map_err(|e| e.to_string())?;
    app.wait_for("stopped")?;
    Ok(())
}

#[component]
pub fn PlatformApp() -> impl IntoElement {
    rust_app::screen(BackgroundFetch::new(), Workmanager::new())
}

#[test]
fn a_press_handler_can_queue_work_on_the_real_backend() -> Result<(), String> {
    let config = EngineConfig {
        clock: Clock::manual(SystemTime::UNIX_EPOCH),
        ..EngineConfig::new(Root::of::<PlatformApp>())
    };
    let mut app = Headless::start(config).map_err(|e| format!("the engine did not start: {e}"))?;
    app.wait_for("idle")?;

    app.press("id:queue").map_err(|e| e.to_string())?;
    app.wait_for("queued demo-work; check in a moment")?;
    app.press("id:stop").map_err(|e| e.to_string())?;
    app.wait_for("stopped")?;
    Ok(())
}
