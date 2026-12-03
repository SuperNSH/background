import type { BackgroundBackend } from "./backend";
import { BackgroundError } from "./errors";
import {
  FETCH_TASK_ID,
  NETWORK_TYPE_ANY,
  NETWORK_TYPE_CELLULAR,
  NETWORK_TYPE_NONE,
  NETWORK_TYPE_NOT_ROAMING,
  NETWORK_TYPE_UNMETERED,
  STATUS_AVAILABLE,
  STATUS_DENIED,
  STATUS_RESTRICTED,
  type FetchConfig,
  type Status,
  type TaskConfig,
  type TaskEvent,
} from "./options";
import { rustBackend } from "./rust";

export class BackgroundFetch {
  static readonly STATUS_RESTRICTED = STATUS_RESTRICTED;
  static readonly STATUS_DENIED = STATUS_DENIED;
  static readonly STATUS_AVAILABLE = STATUS_AVAILABLE;
  static readonly NETWORK_TYPE_NONE = NETWORK_TYPE_NONE;
  static readonly NETWORK_TYPE_ANY = NETWORK_TYPE_ANY;
  static readonly NETWORK_TYPE_UNMETERED = NETWORK_TYPE_UNMETERED;
  static readonly NETWORK_TYPE_NOT_ROAMING = NETWORK_TYPE_NOT_ROAMING;
  static readonly NETWORK_TYPE_CELLULAR = NETWORK_TYPE_CELLULAR;
  static readonly FETCH_TASK_ID = FETCH_TASK_ID;

  private readonly backend: BackgroundBackend;
  private configured = false;
  private onEvent: ((taskId: string) => void) | null = null;
  private onTimeout: ((taskId: string) => void) | null = null;

  constructor(options: { backend?: BackgroundBackend } = {}) {
    this.backend = options.backend ?? rustBackend();
  }

  configure(
    config: FetchConfig,
    onEvent: (taskId: string) => void,
    onTimeout?: (taskId: string) => void,
  ): Promise<Status> {
    const minutes = config.minimumFetchIntervalMinutes;
    if (minutes !== undefined && !(minutes > 0)) {
      return Promise.reject(new BackgroundError("ERR_BACKGROUND_INVALID_ARGUMENT"));
    }
    this.onEvent = onEvent;
    this.onTimeout =
      onTimeout ??
      ((taskId: string) => {
        console.warn(`[BackgroundFetch] default onTimeout fired for ${taskId}; finishing the task`);
        void this.finish(taskId);
      });
    return this.backend.configure(config, this.dispatch).then((status) => {
      this.configured = true;
      return status;
    });
  }

  start(): Promise<Status> {
    if (!this.configured) {
      return Promise.reject(new BackgroundError("ERR_BACKGROUND_NOT_CONFIGURED"));
    }
    return this.backend.start();
  }

  stop(taskId?: string | null): Promise<boolean> {
    if (typeof taskId === "string" && taskId.trim() === "") {
      return Promise.reject(new BackgroundError("ERR_BACKGROUND_INVALID_ARGUMENT"));
    }
    return this.backend.stop(taskId);
  }

  status(): Promise<Status> {
    return this.backend.status();
  }

  scheduleTask(config: TaskConfig): Promise<boolean> {
    if (!this.configured) {
      return Promise.reject(new BackgroundError("ERR_BACKGROUND_NOT_CONFIGURED"));
    }
    if (config.taskId.trim() === "") {
      return Promise.reject(new BackgroundError("ERR_BACKGROUND_INVALID_ARGUMENT"));
    }
    return this.backend.scheduleTask(config);
  }

  finish(taskId: string): Promise<void> {
    return this.backend.finish(taskId);
  }

  private readonly dispatch = (event: TaskEvent): void => {
    if (event.timedOut) this.onTimeout?.(event.taskId);
    else this.onEvent?.(event.taskId);
  };
}
