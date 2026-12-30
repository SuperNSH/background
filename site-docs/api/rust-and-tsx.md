---
title: Rust & TSX API
summary: Public exports of the nsh-background crate and TSX package.
---

## Rust

| Export | Purpose |
|---|---|
| `BackgroundFetch` | `new`, `with_backend`, `configure`, `start`, `stop`, `status`, `schedule_task`, `finish` |
| `Workmanager` | `new`, `with_backend`, `register_one_off_task`, `register_periodic_task`, `cancel_by_unique_name`, `cancel_by_tag`, `cancel_all`, `is_scheduled_by_unique_name`, `get_work_info` |
| `FetchConfig`, `TaskConfig`, `OneOffOptions`, `PeriodicOptions`, `Constraints` | settings |
| `Input`, `InputValue`, `NetworkType`, `TaskType`, `Status`, `WorkInfo`, `WorkState` | values |
| `BackoffPolicy`, `ExistingWorkPolicy`, `ExistingPeriodicWorkPolicy`, `FETCH_TASK_ID` | policies and the fetch task id |
| `Backend`, `BackendFuture`, `TaskEvent`, `TaskHandler`, `WorkRequest`, `WorkKind`, `CancelBy` | platform seam |
| `LocalBackend`, `Limits` | in-process timers, not on wasm |
| `UnsupportedBackend`, `FakeBackend` | unsupported and test backends |
| `BackgroundError`, `ErrorKind` | `kind`, `status`, `code` |
| `NativeBackgroundFetch` and other `Native*` types | native module behind `nsh-background/native` |

## TSX

| Import | Exports |
|---|---|
| `nsh-background` | `BackgroundFetch`, `Workmanager`, `BackgroundBackend`, `rustBackend`, `webBackend`, `WebBackendOptions`, `WebStorage`, `WebLocks` |
| `nsh-background` | `memoryBackend`, `MemoryBackend`, `MemoryBackendConfig` |
| `nsh-background` | `BackgroundError`, `BackgroundErrorCode`, `asBackgroundError` |
| `nsh-background` | `FETCH_TASK_ID`, `NETWORK_TYPE_*` and `STATUS_*` constants |
| `nsh-background` | `FetchConfig`, `TaskConfig`, `TaskEvent`, `OneOffOptions`, `PeriodicOptions`, `Constraints`, `Input`, `InputValue`, `NetworkType`, `TaskType`, `Status`, `WorkInfo`, `WorkState`, `WorkRequest`, `CancelBy`, `BackoffPolicy`, `ExistingWorkPolicy`, `ExistingPeriodicWorkPolicy` |
| `nsh-background/rust` | `rustBackend` |
| `nsh-background/memory` | `memoryBackend` and its types |

`BackgroundFetch` and `Workmanager` use `rustBackend()` when no backend is given, except on the web where they use `webBackend()`. `webBackend()` with no options shares one scheduler per page; pass options (`storage`, `now`, `setTimeout`, `clearTimeout`, `locks`, `listen`, `runTimeoutMs`) for an isolated one.

## Error codes

`ERR_BACKGROUND_NOT_AVAILABLE`, `ERR_BACKGROUND_NOT_CONFIGURED`, `ERR_BACKGROUND_INVALID_ARGUMENT`, `ERR_BACKGROUND_BACKEND`.
