# Changelog

## [0.6.1] - 2026-12-30

- Require NSH 0.12.0.

## [0.6.0] - 2026-12-28

- **Breaking:** `WorkRequest`, `OneOffOptions` and `PeriodicOptions` have two new fields. A custom TSX `BackgroundBackend` must implement the new methods, and a custom Rust `Backend` that overrides `execute` takes the timeout handler as a second argument.
- **Breaking:** a run stays running until it is finished or the handler returns a result. It times out after 10 minutes (9 on Android) and then counts as failed; the timeout goes to its own handler.
- **Breaking:** `stopOnTerminate: false` saves the work and registers it with the system: systemd user timers, launchd, Task Scheduler, JobScheduler and BGTaskScheduler. Where that is impossible (no systemd, Flatpak, Snap, a sandboxed macOS app) it fails with `ERR_BACKGROUND_NOT_AVAILABLE`. `removePersistent()` takes everything away again.
- **Breaking:** a zero or negative period is `ERR_BACKGROUND_INVALID_ARGUMENT`.
- New in Rust and TSX: `execute` with a result and a timeout handler, `finishWithResult`, `startForeground` and `stopForeground` (Android), `removePersistent`, `launchedInBackground` and `stayOpen`. New in Rust: `headless!` for Android and iOS, and the `data-sync` feature.
- On the desktop the system starts the app with `--nsh-background` when work is due, and the app exits when the work is done unless `stayOpen()` is called.
- Retries use the backoff policy, and constraints and the flex interval are applied. Appended work runs after the work before it.
- The iOS Info.plist gains two task identifiers and background modes. The Android manifest gains three permissions, two services and a receiver.
- The Rust API works outside a tokio runtime, timers keep counting while a device sleeps, and apps load again on Windows 10 before version 2004 and Server 2019.
- Limits: TSX handlers do not run on Android while the app is closed; that work waits until the app is opened. The web has no background scheduler. Two open copies of one app can both run the same saved work.

## [0.5.0] - 2026-12-27

- Require NSH 0.11.1.

## [0.4.0] - 2026-12-24

- Require NSH 0.11.0.

## [0.3.0] - 2026-12-18

- Require NSH 0.10.0.

## [0.2.0] - 2026-12-09

- Require NSH 0.9.0, move the TypeScript API to `tsx/`, and add `nsh-background/rust` and `nsh-background/memory` exports.
- CI run [48341498541](https://github.com/SuperNSH/background/actions/runs/48341498541) passed every Linux, Windows, Android and web job; with GitHub's macOS runners unavailable, the macOS and iOS jobs' commands passed locally on 2026-12-09.

## [0.1.0] - 2026-11-24

- First release on crates.io.
