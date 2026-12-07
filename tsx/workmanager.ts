import type { BackgroundBackend } from "./backend";
import { BackgroundError } from "./errors";
import type { OneOffOptions, PeriodicOptions, WorkInfo, WorkRequest } from "./options";
import { rustBackend } from "./rust";

export class Workmanager {
  private readonly backend: BackgroundBackend;

  constructor(options: { backend?: BackgroundBackend } = {}) {
    this.backend = options.backend ?? rustBackend();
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
    };
    await this.backend.register(request);
  }

  async registerPeriodicTask(uniqueName: string, taskName: string, options: PeriodicOptions = {}): Promise<void> {
    this.checkNames(uniqueName, taskName);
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
