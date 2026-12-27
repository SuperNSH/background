import {
  NativeBackgroundFetch,
  type NativeOneOffOptions,
  type NativePeriodicOptions,
  type NativeTaskConfig,
} from "nsh-background/native";
import type { BackgroundBackend } from "./backend";
import { asBackgroundError } from "./errors";
import {
  STATUS_AVAILABLE,
  STATUS_DENIED,
  type CancelBy,
  type FetchConfig,
  type ForegroundOptions,
  type Status,
  type TaskConfig,
  type TaskEvent,
  type TaskResult,
  type Input,
  type WorkInfo,
  type WorkRequest,
  type WorkState,
} from "./options";

export function rustBackend(): BackgroundBackend {
  return new RustBackend();
}

function toStatus(value: number): Status {
  if (value === STATUS_AVAILABLE) return "available";
  if (value === STATUS_DENIED) return "denied";
  return "restricted";
}

function nativeOneOffOptions(request: WorkRequest): NativeOneOffOptions {
  const options: NativeOneOffOptions = { ...request.constraints };
  if (request.initialDelayMs !== undefined) options.initialDelayMs = request.initialDelayMs;
  if (request.existingWorkPolicy !== undefined) options.existingWorkPolicy = request.existingWorkPolicy;
  if (request.backoffPolicy !== undefined) options.backoffPolicy = request.backoffPolicy;
  if (request.backoffPolicyDelayMs !== undefined) options.backoffPolicyDelayMs = request.backoffPolicyDelayMs;
  if (request.tag !== undefined) options.tag = request.tag;
  if (request.input !== undefined) options.input = request.input;
  if (request.stopOnTerminate !== undefined) options.stopOnTerminate = request.stopOnTerminate;
  if (request.startOnBoot !== undefined) options.startOnBoot = request.startOnBoot;
  return options;
}

function nativePeriodicOptions(request: WorkRequest): NativePeriodicOptions {
  const options: NativePeriodicOptions = { ...request.constraints };
  if (request.frequencyMs !== undefined) options.frequencyMs = request.frequencyMs;
  if (request.flexIntervalMs !== undefined) options.flexIntervalMs = request.flexIntervalMs;
  if (request.initialDelayMs !== undefined) options.initialDelayMs = request.initialDelayMs;
  if (request.existingPeriodicWorkPolicy !== undefined) {
    options.existingPeriodicWorkPolicy = request.existingPeriodicWorkPolicy;
  }
  if (request.backoffPolicy !== undefined) options.backoffPolicy = request.backoffPolicy;
  if (request.backoffPolicyDelayMs !== undefined) options.backoffPolicyDelayMs = request.backoffPolicyDelayMs;
  if (request.tag !== undefined) options.tag = request.tag;
  if (request.input !== undefined) options.input = request.input;
  if (request.stopOnTerminate !== undefined) options.stopOnTerminate = request.stopOnTerminate;
  if (request.startOnBoot !== undefined) options.startOnBoot = request.startOnBoot;
  return options;
}

class RustBackend implements BackgroundBackend {
  private readonly native = new NativeBackgroundFetch();
  private onTask: ((event: TaskEvent) => void) | null = null;
  private onWork: ((event: TaskEvent) => void) | null = null;
  private pumping = false;

  status(): Promise<Status> {
    return this.settle(async () => toStatus(await this.native.status()));
  }

  configure(config: FetchConfig, onTask: (event: TaskEvent) => void): Promise<Status> {
    this.onTask = onTask;
    return this.settle(async () => {
      const status = toStatus(await this.native.configure(config));
      this.pump();
      return status;
    });
  }

  start(): Promise<Status> {
    return this.settle(async () => {
      const status = toStatus(await this.native.start());
      this.pump();
      return status;
    });
  }

  stop(taskId?: string | null): Promise<boolean> {
    return this.settle(async () => {
      const stopped = await this.native.stop(taskId);
      if (taskId === undefined || taskId === null) this.pumping = false;
      return stopped;
    });
  }

  scheduleTask(config: TaskConfig): Promise<boolean> {
    const native: NativeTaskConfig = { ...config, periodic: config.periodic ?? false };
    return this.settle(async () => {
      const scheduled = await this.native.scheduleTask(native);
      this.pump();
      return scheduled;
    });
  }

  execute(onWork: (event: TaskEvent) => void): Promise<void> {
    this.onWork = onWork;
    return this.settle(async () => {
      await this.native.execute();
      this.pump();
    });
  }

  finishWithResult(taskId: string, result: TaskResult): Promise<void> {
    return this.settle(() => this.native.finishWithResult(taskId, result));
  }

  startForeground(options: ForegroundOptions): Promise<void> {
    return this.settle(() => this.native.startForeground(options.title, options.text, options.type));
  }

  stopForeground(): Promise<void> {
    return this.settle(() => this.native.stopForeground());
  }

  removePersistent(): Promise<void> {
    return this.settle(() => this.native.removePersistent());
  }

  launchedInBackground(): Promise<boolean> {
    return this.settle(() => this.native.launchedInBackground());
  }

  stayOpen(): Promise<void> {
    return this.settle(() => this.native.stayOpen());
  }

  finish(taskId: string): Promise<void> {
    return this.settle(() => this.native.finish(taskId));
  }

  register(request: WorkRequest): Promise<void> {
    return this.settle(async () => {
      if (request.kind === "oneOff") {
        await this.native.registerOneOffTask(request.uniqueName, request.taskName, nativeOneOffOptions(request));
      } else {
        await this.native.registerPeriodicTask(request.uniqueName, request.taskName, nativePeriodicOptions(request));
      }
      this.pump();
    });
  }

  isScheduled(uniqueName: string): Promise<boolean> {
    return this.settle(() => this.native.isScheduledByUniqueName(uniqueName));
  }

  async workInfo(uniqueName: string): Promise<WorkInfo | null> {
    const info = await this.settle(() => this.native.getWorkInfo(uniqueName));
    return info === null
      ? null
      : {
          uniqueName: info.uniqueName,
          state: info.state as WorkState,
          isPeriodic: info.isPeriodic,
          taskName: info.taskName ?? undefined,
          tags: [...info.tags],
        };
  }

  cancel(by: CancelBy): Promise<void> {
    if (by === "all") return this.settle(() => this.native.cancelAll());
    if ("uniqueName" in by) return this.settle(() => this.native.cancelByUniqueName(by.uniqueName));
    return this.settle(() => this.native.cancelByTag(by.tag));
  }

  private pump(): void {
    if (this.pumping || (this.onTask === null && this.onWork === null)) return;
    this.pumping = true;
    void (async () => {
      try {
        for (;;) {
          const event = await this.native.nextEvent();
          if (event === null) return;
          const handler = event.work ? this.onWork : this.onTask;
          handler?.({ taskId: event.taskId, timedOut: event.timedOut, input: event.input as Input });
        }
      } catch {
        this.pumping = false;
      }
    })();
  }

  private async settle<T>(operation: () => Promise<T>): Promise<T> {
    try {
      return await operation();
    } catch (error: unknown) {
      throw asBackgroundError(error);
    }
  }
}
