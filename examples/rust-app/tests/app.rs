use std::sync::OnceLock;
use std::time::SystemTime;

use nsh_background::{BackgroundFetch, FakeBackend, Input, Workmanager};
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
    assert_eq!(backend.configures(), 1);
    assert_eq!(backend.registers(), 1);

    backend.emit("demo-work", false, Input::new());
    app.press("id:check").map_err(|e| e.to_string())?;
    app.wait_for("demo-work ran")?;

    app.press("id:stop").map_err(|e| e.to_string())?;
    app.wait_for("stopped")?;
    Ok(())
}
