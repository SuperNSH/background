---
title: Overview & Installation
summary: Periodic fetch and scheduled tasks that run while a Native Shell app is running.
---

## What it is

`nsh-background` runs your code on a timer. It offers a background fetch API and a work manager API, in Rust and TSX.

Read this first: the timers live inside your app's process. No operating system scheduler is used, so nothing runs after the app is closed or the system stops it.

## Installation

```bash
# TSX
nsh add nsh-background

# Rust
cargo add nsh-background
```

## Quick Start

Configure a handler, then start. The first fetch event arrives one interval after `start`.

```tsx
import { BackgroundFetch } from "nsh-background";

const background = new BackgroundFetch();

export async function setup(): Promise<void> {
  await background.configure({ minimumFetchIntervalMinutes: 15 }, async (taskId) => {
    await background.finish(taskId);
  });
  await background.start();
}
```

Without a `backend` option, TSX uses `rustBackend()` on native targets and `webBackend()` on the web.

```rust
use nsh_background::{BackgroundError, BackgroundFetch, FetchConfig};
use nsh_core::prelude::*;

pub fn setup() {
    spawn(async {
        if let Err(error) = start() {
            eprintln!("{}", error.code());
        }
    });
}

fn start() -> Result<(), BackgroundError> {
    let background = BackgroundFetch::new();
    background.configure(FetchConfig::default(), |event| {
        let _ = BackgroundFetch::new().finish(&event.task_id);
    })?;
    background.start()?;
    Ok(())
}
```

In Rust, `start`, `schedule_task` and the register calls need a Tokio runtime. In an NSH app, call them inside `spawn(async { ... })`, as above. A plain call from a component or a press handler returns `ERR_BACKGROUND_NOT_AVAILABLE`.

## Platform support

| Platform | Behavior |
|---|---|
| macOS, iOS | in-process timers; fetch interval of at least 15 minutes |
| Android | in-process timers; fetch interval of at least 15 minutes |
| Windows, Linux | in-process timers; no minimum interval |
| Web (TSX only) | timers in the page while it is open; fetch interval of at least 1 second; state in `localStorage`; Web Locks across tabs |
| Rust on wasm32, others | not supported |

On the web, `webBackend()` (the default in a browser) reports status `restricted` because its timers run only while the page is open. `startForeground` rejects with `ERR_BACKGROUND_NOT_AVAILABLE`, and `launchedInBackground` is `false`. The Rust crate on wasm32 still uses `UnsupportedBackend`: status is `restricted`, `configure` fails with `ERR_BACKGROUND_NOT_AVAILABLE`, and `start` then fails with `ERR_BACKGROUND_NOT_CONFIGURED`.

## On the web

Everything `webBackend()` schedules runs only while the page is open: fetch events, `scheduleTask` tasks and workmanager one-off and periodic work are `setTimeout` timers in the page. Closing or reloading the page stops them, and a hidden tab is throttled or frozen by the browser.

- Jobs, their input and work records are stored in `localStorage` under the origin (key `nsh-background:jobs`). Work that came due while the page was closed runs on the next open once a handler is configured, and a run cut off by a reload runs again once its timeout has passed; periodic work fires once for the missed time, then at its next period.
- Deadlines are absolute times, not tick counts. When the page becomes visible or is restored from the back-forward cache, overdue jobs run once, as soon as the page is active. Retry results and backoff policies apply as in the native in-process engine.
- Tabs take a Web Lock (`nsh-background:tick`) around each tick so a due job fires once across open tabs; the event goes to the handler in the tab that takes the tick. Without Web Locks each open tab schedules on its own.
- `status` answers `restricted`, `startForeground` rejects with `ERR_BACKGROUND_NOT_AVAILABLE`, and `launchedInBackground` answers `false`. `stopOnTerminate`, `startOnBoot`, headless, foreground types, constraints, flex intervals and task types are accepted or ignored without effect.
- Every job is stored, and `removePersistent()` clears the store and stops the timers. Two apps served from the same origin share the store.
- There is no service worker, Periodic Background Sync, Background Sync or push support here, so nothing runs after the page is closed. Rust code on wasm32 is not supported.

## Limits

- On the web, constraints such as network type, charging or idle, and flex intervals, have no effect.
- `stopOnTerminate`, `startOnBoot` and headless options cannot make work outlive the process, or on the web the page.
- A run that is never finished times out after 10 minutes (9 minutes on Android) and counts as failed; the timeout goes to the timeout handler.
- Do not use a zero delay for a periodic task, or a zero frequency for periodic work. The timer loop then never returns.

Next: [Schedule work](/background/latest/docs/guides/schedule-work/).
