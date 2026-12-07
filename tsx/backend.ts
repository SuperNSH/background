import type { CancelBy, FetchConfig, Status, TaskConfig, TaskEvent, WorkInfo, WorkRequest } from "./options";

export interface BackgroundBackend {
  status(): Promise<Status>;
  configure(config: FetchConfig, onTask: (event: TaskEvent) => void): Promise<Status>;
  start(): Promise<Status>;
  stop(taskId?: string | null): Promise<boolean>;
  scheduleTask(config: TaskConfig): Promise<boolean>;
  finish(taskId: string): Promise<void>;
  register(request: WorkRequest): Promise<void>;
  isScheduled(uniqueName: string): Promise<boolean>;
  workInfo(uniqueName: string): Promise<WorkInfo | null>;
  cancel(by: CancelBy): Promise<void>;
}
