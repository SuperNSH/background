export type Status = "restricted" | "denied" | "available";

export type NetworkType = "none" | "any" | "unmetered" | "notRoaming" | "cellular";

export type TaskType = "default" | "healthResearch";

export type WorkState = "scheduled" | "running" | "succeeded" | "failed" | "cancelled";

export type ExistingWorkPolicy = "keep" | "replace" | "append" | "update";

export type ExistingPeriodicWorkPolicy = "keep" | "update" | "replace";

export type BackoffPolicy = "linear" | "exponential";

export type TaskResult = "success" | "failure" | "retry" | "pending";

export type ForegroundType = "shortService" | "dataSync";

export interface ForegroundOptions {
  title: string;
  text?: string;
  type?: ForegroundType;
}

export type InputValue = boolean | number | string;

export type Input = Record<string, InputValue>;

export const STATUS_RESTRICTED = 0;
export const STATUS_DENIED = 1;
export const STATUS_AVAILABLE = 2;

export const NETWORK_TYPE_NONE = 0;
export const NETWORK_TYPE_ANY = 1;
export const NETWORK_TYPE_UNMETERED = 2;
export const NETWORK_TYPE_NOT_ROAMING = 3;
export const NETWORK_TYPE_CELLULAR = 4;

export const FETCH_TASK_ID = "flutter_background_fetch";

export interface FetchConfig {
  minimumFetchIntervalMinutes?: number;
  stopOnTerminate?: boolean;
  startOnBoot?: boolean;
  enableHeadless?: boolean;
  forceAlarmManager?: boolean;
  requiredNetworkType?: NetworkType;
  requiresBatteryNotLow?: boolean;
  requiresStorageNotLow?: boolean;
  requiresCharging?: boolean;
  requiresDeviceIdle?: boolean;
}

export interface TaskConfig {
  taskId: string;
  delayMs: number;
  periodic?: boolean;
  taskType?: TaskType;
  requiresNetworkConnectivity?: boolean;
  stopOnTerminate?: boolean;
  startOnBoot?: boolean;
  enableHeadless?: boolean;
  forceAlarmManager?: boolean;
  requiredNetworkType?: NetworkType;
  requiresBatteryNotLow?: boolean;
  requiresStorageNotLow?: boolean;
  requiresCharging?: boolean;
  requiresDeviceIdle?: boolean;
}

export interface Constraints {
  requiredNetworkType?: NetworkType;
  requiresBatteryNotLow?: boolean;
  requiresCharging?: boolean;
  requiresDeviceIdle?: boolean;
  requiresStorageNotLow?: boolean;
}

export interface WorkInfo {
  uniqueName: string;
  state: WorkState;
  isPeriodic: boolean;
  taskName?: string;
  tags: string[];
}

export interface OneOffOptions {
  input?: Input;
  initialDelayMs?: number;
  constraints?: Constraints;
  existingWorkPolicy?: ExistingWorkPolicy;
  backoffPolicy?: BackoffPolicy;
  backoffPolicyDelayMs?: number;
  tag?: string;
  stopOnTerminate?: boolean;
  startOnBoot?: boolean;
}

export interface PeriodicOptions {
  input?: Input;
  frequencyMs?: number;
  flexIntervalMs?: number;
  initialDelayMs?: number;
  constraints?: Constraints;
  existingPeriodicWorkPolicy?: ExistingPeriodicWorkPolicy;
  backoffPolicy?: BackoffPolicy;
  backoffPolicyDelayMs?: number;
  tag?: string;
  stopOnTerminate?: boolean;
  startOnBoot?: boolean;
}

export interface TaskEvent {
  taskId: string;
  timedOut: boolean;
  input: Input;
}

export type CancelBy = { uniqueName: string } | { tag: string } | "all";

export interface WorkRequest {
  kind: "oneOff" | "periodic";
  uniqueName: string;
  taskName: string;
  input: Input;
  initialDelayMs?: number;
  frequencyMs?: number;
  flexIntervalMs?: number;
  constraints?: Constraints;
  existingWorkPolicy?: ExistingWorkPolicy;
  existingPeriodicWorkPolicy?: ExistingPeriodicWorkPolicy;
  backoffPolicy?: BackoffPolicy;
  backoffPolicyDelayMs?: number;
  tag?: string;
  stopOnTerminate?: boolean;
  startOnBoot?: boolean;
}
