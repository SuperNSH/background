import type { BackgroundBackend } from "./backend";
import { BackgroundError, type BackgroundErrorCode } from "./errors";
import type {
  FetchConfig,
  ForegroundOptions,
  Status,
  TaskEvent,
  TaskResult,
  WorkInfo,
  WorkRequest,
} from "./options";

export interface MemoryBackendConfig {
  status?: Status;
  stopAnswer?: boolean;
  scheduleAnswer?: boolean;
  isScheduled?: boolean;
  workInfo?: WorkInfo | null;
}

export interface MemoryBackend extends BackgroundBackend {
  setStatus(status: Status): void;
  setConfigureError(code: BackgroundErrorCode): void;
  setStartError(code: BackgroundErrorCode): void;
  setStopAnswer(answer: boolean): void;
  setScheduleAnswer(answer: boolean): void;
  setRegisterError(code: BackgroundErrorCode): void;
  setCancelError(code: BackgroundErrorCode): void;
  setIsScheduled(answer: boolean): void;
  setWorkInfo(info: WorkInfo | null): void;
  configures(): number;
  starts(): number;
  stops(): number;
  schedules(): number;
  finishes(): number;
  registers(): number;
  cancels(): number;
  emit(event: TaskEvent): void;
  hasHandler(): boolean;
  lastConfig(): FetchConfig | undefined;
  lastRequest(): WorkRequest | undefined;
  emitWork(event: TaskEvent): void;
  lastResult(): TaskResult | undefined;
  foreground(): ForegroundOptions | null;
  setForegroundError(code: BackgroundErrorCode): void;
  removals(): number;
  setLaunchedInBackground(launched: boolean): void;
  stayedOpen(): boolean;
}

export function memoryBackend(config: MemoryBackendConfig = {}): MemoryBackend {
  let status = config.status ?? "available";
  let configureCode: BackgroundErrorCode | undefined;
  let startCode: BackgroundErrorCode | undefined;
  let stopAnswer = config.stopAnswer ?? false;
  let scheduleAnswer = config.scheduleAnswer ?? false;
  let registerCode: BackgroundErrorCode | undefined;
  let cancelCode: BackgroundErrorCode | undefined;
  let isScheduled = config.isScheduled ?? false;
  let workInfo = config.workInfo ?? null;
  let handler: ((event: TaskEvent) => void) | null = null;
  let lastFetchConfig: FetchConfig | undefined;
  let lastWorkRequest: WorkRequest | undefined;
  let configures = 0;
  let starts = 0;
  let stops = 0;
  let schedules = 0;
  let finishes = 0;
  let registers = 0;
  let cancels = 0;
  let worker: ((event: TaskEvent) => void) | null = null;
  let lastResult: TaskResult | undefined;
  let foreground: ForegroundOptions | null = null;
  let foregroundCode: BackgroundErrorCode | undefined;
  let removals = 0;
  let launched = false;
  let stayedOpen = false;

  return {
    execute: async (onWork: (event: TaskEvent) => void) => {
      worker = onWork;
    },
    finishWithResult: async (_taskId: string, result: TaskResult) => {
      finishes += 1;
      lastResult = result;
    },
    startForeground: async (options: ForegroundOptions) => {
      if (foregroundCode !== undefined) {
        const code = foregroundCode;
        foregroundCode = undefined;
        throw new BackgroundError(code);
      }
      foreground = options;
    },
    stopForeground: async () => {
      foreground = null;
    },
    removePersistent: async () => {
      removals += 1;
    },
    launchedInBackground: async () => launched,
    stayOpen: async () => {
      stayedOpen = true;
    },
    emitWork: (event) => {
      worker?.(event);
    },
    lastResult: () => lastResult,
    foreground: () => foreground,
    setForegroundError: (code) => {
      foregroundCode = code;
    },
    removals: () => removals,
    setLaunchedInBackground: (next) => {
      launched = next;
    },
    stayedOpen: () => stayedOpen,
    status: async () => status,
    configure: async (nextConfig: FetchConfig, onTask: (event: TaskEvent) => void) => {
      configures += 1;
      lastFetchConfig = nextConfig;
      handler = onTask;
      if (configureCode !== undefined) {
        const code = configureCode;
        configureCode = undefined;
        throw new BackgroundError(code);
      }
      return status;
    },
    start: async () => {
      starts += 1;
      if (startCode !== undefined) {
        const code = startCode;
        startCode = undefined;
        throw new BackgroundError(code);
      }
      return status;
    },
    stop: async () => {
      stops += 1;
      return stopAnswer;
    },
    scheduleTask: async () => {
      schedules += 1;
      return scheduleAnswer;
    },
    finish: async () => {
      finishes += 1;
    },
    register: async (request: WorkRequest) => {
      registers += 1;
      lastWorkRequest = request;
      if (registerCode !== undefined) {
        const code = registerCode;
        registerCode = undefined;
        throw new BackgroundError(code);
      }
    },
    isScheduled: async () => isScheduled,
    workInfo: async () => workInfo,
    cancel: async () => {
      cancels += 1;
      if (cancelCode !== undefined) {
        const code = cancelCode;
        cancelCode = undefined;
        throw new BackgroundError(code);
      }
    },
    setStatus: (next) => {
      status = next;
    },
    setConfigureError: (code) => {
      configureCode = code;
    },
    setStartError: (code) => {
      startCode = code;
    },
    setStopAnswer: (answer) => {
      stopAnswer = answer;
    },
    setScheduleAnswer: (answer) => {
      scheduleAnswer = answer;
    },
    setRegisterError: (code) => {
      registerCode = code;
    },
    setCancelError: (code) => {
      cancelCode = code;
    },
    setIsScheduled: (answer) => {
      isScheduled = answer;
    },
    setWorkInfo: (info) => {
      workInfo = info;
    },
    configures: () => configures,
    starts: () => starts,
    stops: () => stops,
    schedules: () => schedules,
    finishes: () => finishes,
    registers: () => registers,
    cancels: () => cancels,
    emit: (event) => {
      handler?.(event);
    },
    hasHandler: () => handler !== null,
    lastConfig: () => lastFetchConfig,
    lastRequest: () => lastWorkRequest,
  };
}
