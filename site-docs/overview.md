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
import { rustBackend } from "nsh-background/rust";

const background = new BackgroundFetch({ backend: rustBackend() });

export async function setup(): Promise<void> {
  await background.configure({ minimumFetchIntervalMinutes: 15 }, async (taskId) => {
    await background.finish(taskId);
  });
  await background.start();
}
```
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
| Web and others | not supported |

On the web, status is `restricted`, `configure` fails with `ERR_BACKGROUND_NOT_AVAILABLE`, and TSX `start` then fails with `ERR_BACKGROUND_NOT_CONFIGURED`.

## Limits

- Constraints such as network type, charging or idle are accepted but not checked.
- Flex interval and backoff settings are ignored.
- `stopOnTerminate`, `startOnBoot` and headless options cannot make work outlive the process.
- `finish` does nothing and the built-in timers never report a timeout.
- Do not use a zero delay for a periodic task, or a zero frequency for periodic work. The timer loop then never returns.

Next: [Schedule work](/background/latest/docs/guides/schedule-work/).
