---
title: Schedule Work
summary: One-off and periodic work, task input, cancelling and testing.
---

## Register work

Work events are delivered to the handler given to `configure`. The event's task id is the task name you registered. If no handler is configured yet, the event is held until one is.

The TSX `BackgroundFetch` handler receives only the task id. To read the input of a task, configure the backend directly, which passes the whole event.

```tsx
import { Workmanager } from "nsh-background";
import { rustBackend } from "nsh-background/rust";

const backend = rustBackend();
const work = new Workmanager({ backend });

export async function scheduleSync(): Promise<void> {
  await backend.configure({}, (event) => {
    console.log(event.taskId, event.input.account);
  });
  await work.registerOneOffTask("sync-once", "sync", {
    input: { account: "main" },
    initialDelayMs: 2000,
    tag: "sync",
  });
}
```
```rust
use std::time::Duration;
use nsh_background::{
    BackgroundError, BackgroundFetch, FetchConfig, InputValue, OneOffOptions, Workmanager,
};
use nsh_core::prelude::*;

pub fn schedule_sync() {
    spawn(async {
        if let Err(error) = sync_once() {
            eprintln!("{}", error.code());
        }
    });
}

fn sync_once() -> Result<(), BackgroundError> {
    BackgroundFetch::new().configure(FetchConfig::default(), |event| {
        let account = event.input.iter().find(|(key, _)| key == "account");
        println!("{} {:?}", event.task_id, account);
    })?;
    Workmanager::new().register_one_off_task(
        "sync-once",
        "sync",
        OneOffOptions {
            input: vec![("account".to_owned(), InputValue::String("main".to_owned()))],
            initial_delay: Some(Duration::from_secs(2)),
            tag: Some("sync".to_owned()),
            ..OneOffOptions::default()
        },
    )
}
```

In Rust, the register calls need a Tokio runtime, so make them inside `spawn(async { ... })`.

## Repeat work

Periodic work defaults to every 15 minutes.

```tsx
import { Workmanager } from "nsh-background";
import { rustBackend } from "nsh-background/rust";

const work = new Workmanager({ backend: rustBackend() });

export async function scheduleCleanup(): Promise<void> {
  await work.registerPeriodicTask("cleanup", "cleanup", {
    frequencyMs: 60 * 60 * 1000,
    existingPeriodicWorkPolicy: "keep",
  });
}
```
```rust
use std::time::Duration;
use nsh_background::{ExistingPeriodicWorkPolicy, PeriodicOptions, Workmanager};
use nsh_core::prelude::*;

pub fn schedule_cleanup() {
    spawn(async {
        let registered = Workmanager::new().register_periodic_task(
            "cleanup",
            "cleanup",
            PeriodicOptions {
                frequency: Some(Duration::from_secs(60 * 60)),
                existing_periodic_work_policy: Some(ExistingPeriodicWorkPolicy::Keep),
                ..PeriodicOptions::default()
            },
        );
        if let Err(error) = registered {
            eprintln!("{}", error.code());
        }
    });
}
```

Registering a name that is still live keeps the old entry when the policy is `keep` or unset. `replace` starts the new request on its own delay, `update` swaps the request under the same name and keeps its scheduled time, and `append` queues the new request to run after the current one finishes.

## Cancel and inspect

```tsx
import { Workmanager } from "nsh-background";
import { rustBackend } from "nsh-background/rust";

const work = new Workmanager({ backend: rustBackend() });

export async function cancelSync(): Promise<void> {
  const info = await work.getWorkInfo("sync-once");
  if (info) await work.cancelByTag("sync");
}
```
```rust
use nsh_background::{BackgroundError, Workmanager};

pub fn cancel_sync() -> Result<(), BackgroundError> {
    let work = Workmanager::new();
    if work.get_work_info("sync-once")?.is_some() {
        work.cancel_by_tag("sync")?;
    }
    Ok(())
}
```

`stop` on `BackgroundFetch` with no task id stops the fetch timer, scheduled tasks and all work. With a task id it stops only that scheduled task.

## On the web

The snippets above pass `rustBackend()` explicitly. In a browser, omit `backend` to use the default `webBackend()`, or import `webBackend` from `nsh-background` and pass it; `rustBackend()` on wasm32 remains unsupported. Everything `webBackend()` schedules runs only while the page is open. Jobs, work records and input are stored in `localStorage`, overdue work runs when the app is opened again and a handler is configured, and retries back off as on the in-process engine. Open tabs take a Web Lock around each tick so a due job fires once; its event goes to the handler in the tab that takes the tick. `status` answers `restricted`, `startForeground` rejects with `ERR_BACKGROUND_NOT_AVAILABLE`, and `removePersistent` clears the store. There is no service worker, Periodic Background Sync, Background Sync or push support.

## Test without timers

`memoryBackend` lets a test fire events by hand. In Rust, pass `FakeBackend` to `with_backend` and call `emit`.

```tsx
import { BackgroundFetch, FETCH_TASK_ID, memoryBackend } from "nsh-background";

const backend = memoryBackend();
const background = new BackgroundFetch({ backend });

export async function fireOnce(): Promise<string[]> {
  const seen: string[] = [];
  await background.configure({}, (taskId) => seen.push(taskId));
  backend.emit({ taskId: FETCH_TASK_ID, timedOut: false, input: {} });
  return seen;
}
```
```rust
use nsh_background::{BackgroundError, BackgroundFetch, FakeBackend, FetchConfig};

pub fn fake() -> Result<(), BackgroundError> {
    let backend = FakeBackend::new();
    let background = BackgroundFetch::with_backend(backend.clone());
    background.configure(FetchConfig::default(), |_event| {})?;
    backend.emit("flutter_background_fetch", false, Vec::new());
    Ok(())
}
```
