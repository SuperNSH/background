# nsh-background

Periodic and deferred work while an app is backgrounded, within OS limits, for [Native Shell](https://nsh.dev) apps in Rust and in TSX. The names follow Flutter's [`background_fetch`](https://pub.dev/packages/background_fetch) and [`workmanager`](https://pub.dev/packages/workmanager) and React Native's [`react-native-background-fetch`](https://github.com/transistorsoft/react-native-background-fetch), so an app that knows them knows this one.

What it does:

- Runs the `background_fetch` API: `configure`, `start`, `stop`, `status`, `scheduleTask`, `finish`.
- Runs workmanager's registration API: `registerOneOffTask`, `registerPeriodicTask`, `cancelByUniqueName`, `cancelByTag`, `cancelAll`, `isScheduledByUniqueName`, `getWorkInfo`.
- Carries the references' constants: `STATUS_RESTRICTED` through `STATUS_AVAILABLE`, `NETWORK_TYPE_NONE` through `NETWORK_TYPE_CELLULAR`, and `FETCH_TASK_ID`.
- Keeps work input as booleans, numbers and strings, and returns it on the event the work fires.
- Reports failures with stable codes such as `ERR_BACKGROUND_NOT_CONFIGURED` or `ERR_BACKGROUND_INVALID_ARGUMENT`.

The engine is in-process: tasks run on timers the app owns, with the platform's floors, while the process lives. On the web, TSX apps use a browser backend whose timers run only while the page is open: jobs are kept in `localStorage` and tabs share a Web Lock. Rust code on wasm32 is still unsupported. Native OS schedulers are not integrated yet.

`docs/parity.md` lists every reference name and what it does here. `docs/decisions.md` says why each choice was made.

## Install

In the app's directory:

```sh
nsh add nsh-background
```

Needs NSH 0.11.1 or later.

The TSX imports are `nsh-background`, `nsh-background/rust` and `nsh-background/memory`. `webBackend` is exported from `nsh-background`.

## Try the demo

The demo in `examples/demo` queues a one-off task on the default backend and shows the event when it fires. Open it on the web at https://supernsh.github.io/background/ (there `webBackend` runs the task in the page while it is open, and `status` reports `restricted`), or download a build of the latest `master`:

| Platform | Download |
|---|---|
| macOS (Apple silicon) | [background-demo-macos-arm64.zip](https://github.com/SuperNSH/background/releases/latest/download/background-demo-macos-arm64.zip) |
| macOS (Intel) | [background-demo-macos-x86_64.zip](https://github.com/SuperNSH/background/releases/latest/download/background-demo-macos-x86_64.zip) |
| Linux x86_64 | [background-demo-linux-x86_64.tar.gz](https://github.com/SuperNSH/background/releases/latest/download/background-demo-linux-x86_64.tar.gz) |
| Linux arm64 | [background-demo-linux-arm64.tar.gz](https://github.com/SuperNSH/background/releases/latest/download/background-demo-linux-arm64.tar.gz) |
| Windows x86_64 | [background-demo-windows-x86_64.zip](https://github.com/SuperNSH/background/releases/latest/download/background-demo-windows-x86_64.zip) |
| Windows arm64 | [background-demo-windows-arm64.zip](https://github.com/SuperNSH/background/releases/latest/download/background-demo-windows-arm64.zip) |
| iOS simulator | [background-demo-ios-simulator.zip](https://github.com/SuperNSH/background/releases/latest/download/background-demo-ios-simulator.zip) |
| Android (arm64) | [background-demo-android.apk](https://github.com/SuperNSH/background/releases/latest/download/background-demo-android.apk) |
| Web (static site) | [background-demo-web.tar.gz](https://github.com/SuperNSH/background/releases/latest/download/background-demo-web.tar.gz) |

- **macOS:** the app is signed ad hoc, not notarized, and needs macOS 14 or later. Clear the browser quarantine before opening it: `xattr -dr com.apple.quarantine <the unzipped .app>`.
- **iOS simulator:** an arm64 simulator build, so it needs Xcode with an iOS simulator runtime on an Apple silicon Mac. Unzip and install it on a booted simulator with `xcrun simctl install booted <the unzipped .app>`, or drag the `.app` onto the simulator window.

## Install and use it in Rust

Add the crate to `Cargo.toml`:

```toml
[dependencies]
nsh-background = "0.6"
```

```rust
use std::time::Duration;

use nsh_background::{BackgroundFetch, FetchConfig, OneOffOptions, Workmanager};

let fetch = BackgroundFetch::new();
fetch.configure(FetchConfig::default(), |event| {
    println!("{} fired", event.task_id);
})?;
fetch.start()?;

let work = Workmanager::new();
work.register_one_off_task(
    "sync",
    "sync-task",
    OneOffOptions {
        initial_delay: Some(Duration::from_secs(30)),
        ..OneOffOptions::default()
    },
)?;

fetch.stop(None)?;
```

A work event reaches the handler the last `configure` stored. Work registered before that waits until the next `configure`. The handler runs on the backend's thread, not the UI thread, so an app sends its result to the UI through a channel and reads it there; `examples/rust-app` shows that queue and a button that drains it.

## Install and use it in TSX

After `nsh add nsh-background`, import as below. From a local checkout instead, add a path dependency in the app's `nsh.json`:

```json
{
  "name": "My app",
  "id": "com.example.app",
  "version": "0.1.0",
  "build": 1,
  "entry": "App.tsx",
  "dependencies": {
    "nsh-background": { "path": "path/to/background" }
  }
}
```

```tsx
import { BackgroundFetch, Workmanager } from "nsh-background";

const fetch = new BackgroundFetch();
const work = new Workmanager();

await fetch.configure({ minimumFetchIntervalMinutes: 15 }, (taskId) => {
  console.log(`${taskId} fired`);
});
await work.registerOneOffTask("sync", "sync-task", { initialDelayMs: 30_000 });

const status = await fetch.status();
await fetch.stop();
```

Without a `backend` option, `BackgroundFetch` and `Workmanager` use `rustBackend()` on native targets and `webBackend()` on the web. You can pass `{ backend: webBackend() }` or `{ backend: rustBackend() }` to choose one explicitly. `examples/demo` is a complete app that uses the default backend. `examples/tsx-app` holds the TSX example and `nsh test` suite, and `examples/rust-app` holds the Rust example and headless test.

## Platforms

| Platform | Engine | Status |
|---|---|---|
| iOS, macOS | in-process tokio timers, 15-minute fetch floor | Builds in CI |
| Android | in-process tokio timers, 15-minute fetch floor | Builds in CI |
| Windows | in-process tokio timers, no floor | Builds and tests in CI |
| Linux | in-process tokio timers, no floor | Builds and tests in CI |
| Web | TSX only: timers in the page while it is open, `localStorage` state, Web Locks across tabs | CI runs the TSX tests and the demo in headless Chrome; Rust on wasm32 remains unsupported |

Limits:

- **The engine lives with the process.** Work stops when the app terminates. BGTaskScheduler, WorkManager and Windows `BackgroundTaskBuilder` are pending per-platform integration; until then nothing survives the process.
- **The OS owns timing on a device.** The apple and android floors are 15 minutes for the fetch interval; a shorter configured fetch interval is lifted to the floor. Periodic work keeps its registered frequency, because the in-process engine does not apply the floor to it yet. Desktop has no floor. OS schedulers may still delay or skip work.
- **Web (TSX) runs only while the page is open.** `webBackend()` schedules against absolute deadlines with `setTimeout` and stores jobs and work records in `localStorage` under the page's origin. A closed, reloaded or suspended tab runs nothing; saved work that came due in the meantime runs on the next tick after the page is open and a handler is configured. A run cut off by a reload runs again once its timeout has passed. Browsers throttle and freeze hidden tabs, and periodic work catches up once when the page becomes visible again rather than once per missed period. `status` answers `restricted`, `startForeground` rejects with `ERR_BACKGROUND_NOT_AVAILABLE`, `launchedInBackground` is `false`, and `stopOnTerminate`, `startOnBoot`, headless, constraints, flex intervals and task types have no effect. Every job is persisted, and `removePersistent` clears the store. Tabs take a Web Lock (`nsh-background:tick`) around each tick so a due job fires once; without Web Locks each open tab schedules on its own. There is no service worker, Periodic Background Sync, Background Sync or push.
- **Rust on wasm32 is unsupported.** The Rust crate still selects `UnsupportedBackend` there: `status` answers `restricted`, `configure` and work registration reject with `ERR_BACKGROUND_NOT_AVAILABLE`, `start` and `scheduleTask` answer `ERR_BACKGROUND_NOT_CONFIGURED`, `stop` answers `false`, and the query calls answer plainly. Use the TSX API on the web.
- **The web ignores constraints.** `Constraints`, flex intervals, task types and the Android- and iOS-only config fields have no effect there. Retries back off according to `backoffPolicy` and `backoffPolicyDelayMs`. `docs/parity.md` marks each row.

## Layout

- `src/`: the Rust crate and native module — API in `lib.rs`, `backend.rs`, `scheduler.rs`, `work.rs`, `local.rs`, `fake.rs`, `native.rs`, and platform bridges under `src/platform/`.
- `tsx/`: the TypeScript API (`index.ts`, `fetch.ts`, `workmanager.ts`, `options.ts`, `errors.ts`, `backend.ts`, `rust.ts`, `memory.ts`, `web.ts`, `default.ts`).
- `tests/`: Rust integration tests (`fetch.rs`, `work.rs`, `errors.rs`, `android.rs`, `windows.rs`).
- `examples/demo/`: NSH demo app packaged for all nine targets, with a browser test in `examples/demo/tests/`.
- `examples/tsx-app/`: TSX example and `nsh test` suite, including `tests/web.test.ts` for `webBackend`.
- `examples/rust-app/`: Rust example and `nsh_testing::Headless` test.
- `docs/`: `brief.md`, `goals.md`, `decisions.md`, `parity.md`.

## What CI does, and what it does not

CI runs on every push to `master` and on pull requests:

- **Format**: `cargo fmt --all -- --check` for the root crate and `examples/rust-app`.
- **Rust** on Linux, macOS and Windows: Clippy with `-D warnings` over all targets and the test suite for `nsh-background` and `examples/rust-app`. The macOS job also runs Clippy for iOS and the iOS simulator, with `--all-targets`.
- **Package**: `scripts/publish-crates.sh verify` and `scripts/check-nsh-add.sh`, which installs the packaged `.crate` into a fresh TSX app with `nsh add --path` and checks all three exports.
- **Cross-check** for Android, wasm and Windows: Clippy for each target, with `--all-targets` on the Android and Windows entries so `tests/android.rs` and `tests/windows.rs` compile there.
- **TypeScript**: `nsh check`, `nsh build` with no warnings, and `nsh test` in `examples/tsx-app` (`web.test.ts` drives `webBackend` with fake browser storage, timers, locks and visibility), plus `nsh check` in `examples/demo`.
- **Browser**: `nsh test --target web tests/web.test.tsx` in `examples/demo` runs the demo in headless Chrome through NSH's web runtime.
- **Demo**, on `master` only (or manual dispatch with `demo: true`): NSH 0.11.1 is installed with its official installer, `examples/demo` is packaged for macOS, Linux and Windows (x86_64 and arm64), the iOS simulator, Android and web, and the `latest` release is replaced with those nine builds. The Apple builds are added once GitHub has a free Mac; until then the release keeps the previous ones.
- **Pages**, on `master` only: the demo's web build is deployed to GitHub Pages at https://supernsh.github.io/background/.

CI does **not** run a native OS scheduler, because none is integrated. The platform tests are compile-only on Android and iOS; the Windows test runs on `windows-latest`. No real device, emulator or simulator runs the library; the web job uses headless Chrome and does not install or test service workers.

## Development

Nothing builds on a developer's machine. Compile, test and package in CI, and read the results with `gh run`. `cargo fmt` is the only local command the repo expects.

## License

MIT, as in [LICENSE](LICENSE).
