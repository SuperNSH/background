import type { BackgroundBackend } from "./backend";
import { BackgroundError } from "./errors";
import type {
  OneOffOptions,
  PeriodicOptions,
  TaskEvent,
  TaskResult,
  WorkInfo,
  WorkRequest,
} from "./options";
import { defaultBackend } from "./default";

export class Workmanager {
  private readonly backend: BackgroundBackend;

  constructor(options: { backend?: BackgroundBackend } = {}) {
    this.backend = options.backend ?? defaultBackend();
  }

  async execute(
    handler: (event: TaskEvent) => TaskResult | void | Promise<TaskResult | void>,
    onTimeout?: (event: TaskEvent) => void | Promise<void>,
  ): Promise<void> {
    await this.backend.execute((event) => {
      if (event.timedOut) void this.expire(onTimeout, event);
      else void this.perform(handler, event);
    });
  }

  private async expire(
    onTimeout: ((event: TaskEvent) => void | Promise<void>) | undefined,
    event: TaskEvent,
  ): Promise<void> {
    try {
      await onTimeout?.(event);
    } catch (error: unknown) {
      console.error(`[Workmanager] the timeout handler for ${event.taskId} failed: ${String(error)}`);
    }
  }

  private async perform(
    handler: (event: TaskEvent) => TaskResult | void | Promise<TaskResult | void>,
    event: TaskEvent,
  ): Promise<void> {
    let result: TaskResult;
    try {
      result = (await handler(event)) ?? "success";
    } catch (error: unknown) {
      console.error(`[Workmanager] the handler for ${event.taskId} failed: ${String(error)}`);
      result = "failure";
    }
    if (result === "pending") return;
    try {
      await this.backend.finishWithResult(event.taskId, result);
    } catch (error: unknown) {
      console.error(`[Workmanager] could not finish ${event.taskId}: ${String(error)}`);
    }
  }

  async registerOneOffTask(uniqueName: string, taskName: string, options: OneOffOptions = {}): Promise<void> {
    this.checkNames(uniqueName, taskName);
    const request: WorkRequest = {
      kind: "oneOff",
      uniqueName,
      taskName,
      input: options.input ?? {},
      initialDelayMs: options.initialDelayMs,
      constraints: options.constraints,
      existingWorkPolicy: options.existingWorkPolicy,
      backoffPolicy: options.backoffPolicy,
      backoffPolicyDelayMs: options.backoffPolicyDelayMs,
      tag: options.tag,
      stopOnTerminate: options.stopOnTerminate,
      startOnBoot: options.startOnBoot,
    };
    await this.backend.register(request);
  }

  async registerPeriodicTask(uniqueName: string, taskName: string, options: PeriodicOptions = {}): Promise<void> {
    this.checkNames(uniqueName, taskName);
    if (options.frequencyMs !== undefined && !(options.frequencyMs > 0)) {
      throw new BackgroundError("ERR_BACKGROUND_INVALID_ARGUMENT");
    }
    const request: WorkRequest = {
      kind: "periodic",
      uniqueName,
      taskName,
      input: options.input ?? {},
      initialDelayMs: options.initialDelayMs,
      frequencyMs: options.frequencyMs,
      flexIntervalMs: options.flexIntervalMs,
      constraints: options.constraints,
      existingPeriodicWorkPolicy: options.existingPeriodicWorkPolicy,
      backoffPolicy: options.backoffPolicy,
      backoffPolicyDelayMs: options.backoffPolicyDelayMs,
      tag: options.tag,
      stopOnTerminate: options.stopOnTerminate,
      startOnBoot: options.startOnBoot,
    };
    await this.backend.register(request);
  }

  async cancelByUniqueName(uniqueName: string): Promise<void> {
    this.checkNames(uniqueName);
    await this.backend.cancel({ uniqueName });
  }

  async cancelByTag(tag: string): Promise<void> {
    this.checkNames(tag);
    await this.backend.cancel({ tag });
  }

  async cancelAll(): Promise<void> {
    await this.backend.cancel("all");
  }

  async isScheduledByUniqueName(uniqueName: string): Promise<boolean> {
    this.checkNames(uniqueName);
    return this.backend.isScheduled(uniqueName);
  }

  async getWorkInfo(uniqueName: string): Promise<WorkInfo | null> {
    this.checkNames(uniqueName);
    return this.backend.workInfo(uniqueName);
  }

  private checkNames(...names: string[]): void {
    if (names.some((name) => name.trim() === "")) {
      throw new BackgroundError("ERR_BACKGROUND_INVALID_ARGUMENT");
    }
  }
}
