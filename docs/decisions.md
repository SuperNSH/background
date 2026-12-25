# Decisions

## Open

None. The three STEP 0 questions are settled below. The work they leave pending is listed in [parity.md](parity.md) under Known gaps.

## Decided

1. **NSH version: 0.10.1 from crates.io.** The crate started on 0.4.0 and moved with the SuperNSH set: 0.5.0, 0.5.1, 0.6.0, 0.8.0, and 0.8.1 with the unified root layout, then 0.9.0, 0.10.0, and to 0.10.1 on 2026-12-18. Nothing in this area needs an unreleased `main`-branch feature — the scheduling is our own engine.
2. **Approach: one `Backend` trait, in-process engine first.** The first backend is a tokio-timer engine inside the app's process — the brief's "desktop threads otherwise" line, applied to every target — with a per-target fetch floor. Native OS schedulers (BGTaskScheduler, WorkManager, Windows `BackgroundTaskBuilder`) are pending per-platform integration behind the same trait; until one lands, the in-process engine is the behavior for as long as the process lives.
3. **Platforms: apple, android, windows and linux in; web out.** The four are in-process engine targets with a pinned fetch floor: apple and android 15 minutes, windows and linux none. Web is an unsupported target: `status` answers Restricted; `configure` and work registration fail with `ERR_BACKGROUND_NOT_AVAILABLE`; `start` and `scheduleTask` answer `ERR_BACKGROUND_NOT_CONFIGURED` because configure never succeeds; `stop` answers `false`, and the query calls answer plainly.
4. **Native-to-TSX events are pulled.** The native module's handler queues each event, and the TS backend awaits `nextEvent` in a loop. NSH's `Callback` is `Rc`-based and posts only on the engine thread, and the crate's handler must be `Send + Sync`, so a callback could not be captured by it. This replaces the earlier wait for an NSH bridge; see Known gaps in `parity.md` for the tests and what is unverified.
5. **STEP 0 clone outcome (2026-11-09).** All five reference repos cloned at depth 1 into `.refs/`: `fluttercommunity/flutter_workmanager`, `transistorsoft/flutter_background_fetch`, `transistorsoft/react-native-background-fetch`, `longbridge/nsh`, `SuperNSH/biometrics`. No URL failed; no substitution was needed.
6. **Verification split.** CI compiles every platform file — the macOS `rust` job covers `aarch64-apple-ios` and `aarch64-apple-ios-sim`, the `cross-check` matrix `aarch64-linux-android`, `wasm32-unknown-unknown` and `x86_64-pc-windows-gnu`, with `linux.rs` compiled natively by the `rust` job. `tests/windows.rs` runs on the `windows-latest` rust job and compiles under the Windows cross-check; `tests/android.rs` is compile-only. Stated in full in [parity.md](parity.md) under Verification.
