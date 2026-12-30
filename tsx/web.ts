import type { BackgroundBackend } from "./backend";
import { BackgroundError } from "./errors";
import {
  FETCH_TASK_ID,
  type CancelBy,
  type FetchConfig,
  type ForegroundOptions,
  type Input,
  type Status,
  type TaskConfig,
  type TaskEvent,
  type TaskResult,
  type WorkInfo,
  type WorkRequest,
  type WorkState,
} from "./options";

const STORAGE_KEY = "nsh-background:jobs";
const TICK_LOCK = "nsh-background:tick";
const FETCH_KEY = "fetch";
const TASK_PREFIX = "task:";
const WORK_PREFIX = "work:";
const SHORTEST_PERIOD_MS = 1000;
const DEFAULT_FREQUENCY_MS = 15 * 60 * 1000;
const RUN_TIMEOUT_MS = 10 * 60 * 1000;
const LONGEST_SLEEP_MS = 30_000;
const SHORTEST_SLEEP_MS = 10;
const SHORTEST_BACKOFF_MS = 10_000;
const LONGEST_BACKOFF_MS = 5 * 60 * 60 * 1000;
const DEFAULT_BACKOFF_MS = 30_000;

export interface WebStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export interface WebLocks {
  request(
    name: string,
    options: { ifAvailable: boolean },
    callback: (lock: unknown | null) => void | Promise<void>,
  ): Promise<void>;
}

export interface WebBackendOptions {
  storage?: WebStorage;
  now?: () => number;
  setTimeout?: (callback: () => void, ms: number) => number;
  clearTimeout?: (handle: number) => void;
  locks?: WebLocks | null;
  listen?: (wake: () => void) => void;
  runTimeoutMs?: number;
}

interface Spec {
  eventId: string;
  periodMs: number | null;
  delayMs: number;
  input: Input;
  tags: string[];
  backoffMs: number;
  linearBackoff: boolean;
}

interface Job {
  spec: Spec;
  state: WorkState;
  dueMs: number;
  attempts: number;
  queue: Spec[];
  generation: string;
  startedMs?: number;
}

type Jobs = Record<string, Job>;

interface Run {
  id: number;
  key: string;
  generation: string;
  event: TaskEvent;
  byWorker: boolean;
  deadlineMs: number;
}

type Outcome = "success" | "failure" | "retry" | "timedOut";

interface ResolvedEnv {
  storage: WebStorage;
  now: () => number;
  setTimeout: (callback: () => void, ms: number) => number;
  clearTimeout: (handle: number) => void;
  locks: WebLocks | null;
  listen: (wake: () => void) => void;
  runTimeoutMs: number;
}

interface EventTargetLike {
  addEventListener(type: string, listener: (event?: { key?: string | null }) => void): void;
  readonly visibilityState?: string;
}

function browserStorage(): WebStorage | undefined {
  try {
    const storage = (globalThis as { localStorage?: WebStorage }).localStorage;
    return storage !== undefined && typeof storage.getItem === "function" ? storage : undefined;
  } catch {
    return undefined;
  }
}

function memoryStorage(): WebStorage {
  const values = new Map<string, string>();
  return {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => {
      values.set(key, value);
    },
    removeItem: (key) => {
      values.delete(key);
    },
  };
}

function browserLocks(): WebLocks | null {
  const locks = (globalThis as { navigator?: { locks?: WebLocks } }).navigator?.locks;
  return locks ?? null;
}

function browserListen(wake: () => void): void {
  const doc = (globalThis as { document?: EventTargetLike }).document;
  if (doc !== undefined) {
    doc.addEventListener("visibilitychange", () => {
      if (doc.visibilityState === "visible") wake();
    });
  }
  const win = (globalThis as { window?: EventTargetLike }).window;
  if (win !== undefined) {
    win.addEventListener("pageshow", () => wake());
    win.addEventListener("storage", (event) => {
      if (event === undefined || event.key === null || event.key === STORAGE_KEY) wake();
    });
  }
}

function environment(options: WebBackendOptions): ResolvedEnv {
  return {
    storage: options.storage ?? browserStorage() ?? memoryStorage(),
    now: options.now ?? (() => Date.now()),
    setTimeout: options.setTimeout ?? ((callback, ms) => setTimeout(callback, ms)),
    clearTimeout: options.clearTimeout ?? ((handle) => clearTimeout(handle)),
    locks: options.locks !== undefined ? options.locks : browserLocks(),
    listen: options.listen ?? browserListen,
    runTimeoutMs: Math.max(1, options.runTimeoutMs ?? RUN_TIMEOUT_MS),
  };
}

function isJob(value: unknown): value is Job {
  if (value === null || typeof value !== "object") return false;
  const job = value as Record<string, unknown>;
  const specValue = job.spec;
  if (specValue === null || typeof specValue !== "object") return false;
  const spec = specValue as Record<string, unknown>;
  if (typeof spec.eventId !== "string") return false;
  if (spec.periodMs !== null && typeof spec.periodMs !== "number") return false;
  if (typeof spec.delayMs !== "number" || typeof spec.backoffMs !== "number") return false;
  if (typeof spec.linearBackoff !== "boolean") return false;
  const input = spec.input;
  if (input === null || typeof input !== "object") return false;
  if (!Array.isArray(spec.tags)) return false;
  if (typeof job.dueMs !== "number" || typeof job.attempts !== "number") return false;
  if (typeof job.generation !== "string" || !Array.isArray(job.queue)) return false;
  return (
    job.state === "scheduled" ||
    job.state === "running" ||
    job.state === "succeeded" ||
    job.state === "failed" ||
    job.state === "cancelled"
  );
}

function parseJobs(raw: string | null): Jobs {
  if (raw === null || raw === "") return {};
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const jobs: Jobs = {};
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (isJob(value)) jobs[key] = value;
    }
    return jobs;
  } catch {
    return {};
  }
}

function isLive(job: Job): boolean {
  return job.state === "scheduled" || job.state === "running";
}

function backoffAfter(spec: Spec, attempts: number): number {
  const base = spec.backoffMs === 0 ? DEFAULT_BACKOFF_MS : Math.max(spec.backoffMs, SHORTEST_BACKOFF_MS);
  const factor = spec.linearBackoff ? Math.max(attempts, 1) : 2 ** Math.min(Math.max(attempts - 1, 0), 32);
  return Math.min(base * factor, LONGEST_BACKOFF_MS);
}

function fetchSpec(config: FetchConfig): Spec {
  const minutes = config.minimumFetchIntervalMinutes ?? 15;
  const period = Math.max(minutes * 60_000, SHORTEST_PERIOD_MS);
  return {
    eventId: FETCH_TASK_ID,
    periodMs: period,
    delayMs: period,
    input: {},
    tags: [],
    backoffMs: 0,
    linearBackoff: false,
  };
}

function taskSpec(config: TaskConfig): Spec {
  const period = config.periodic === true ? Math.max(config.delayMs, SHORTEST_PERIOD_MS) : null;
  return {
    eventId: config.taskId,
    periodMs: period,
    delayMs: period ?? Math.max(config.delayMs, 0),
    input: {},
    tags: [],
    backoffMs: 0,
    linearBackoff: false,
  };
}

function workSpec(request: WorkRequest): Spec {
  const period =
    request.kind === "periodic" ? Math.max(request.frequencyMs ?? DEFAULT_FREQUENCY_MS, SHORTEST_PERIOD_MS) : null;
  return {
    eventId: request.taskName,
    periodMs: period,
    delayMs: Math.max(request.initialDelayMs ?? 0, 0),
    input: { ...request.input },
    tags: request.tag !== undefined ? [request.tag] : [],
    backoffMs: request.backoffPolicyDelayMs ?? 0,
    linearBackoff: request.backoffPolicy === "linear",
  };
}

class WebBackend implements BackgroundBackend {
  private readonly env: ResolvedEnv;
  private jobs: Jobs = {};
  private lastRaw: string | null = null;
  private onTask: ((event: TaskEvent) => void) | null = null;
  private worker: ((event: TaskEvent) => void) | null = null;
  private config: FetchConfig | null = null;
  private runs = new Map<number, Run>();
  private nextRunId = 1;
  private sequence = 0;
  private timer: number | null = null;
  private ticking = false;
  private again = false;
  private stalled = false;

  constructor(env: ResolvedEnv) {
    this.env = env;
    this.refresh();
    env.listen(() => this.kick());
  }

  private newGeneration(): string {
    this.sequence += 1;
    return `${this.env.now().toString(36)}-${this.sequence.toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
  }

  private refresh(): void {
    let raw: string | null = null;
    try {
      raw = this.env.storage.getItem(STORAGE_KEY);
    } catch {
      this.jobs = {};
      this.lastRaw = null;
      return;
    }
    if (raw === this.lastRaw) return;
    this.lastRaw = raw;
    this.jobs = parseJobs(raw);
  }

  private update<T>(fn: () => T): T {
    this.refresh();
    const before = JSON.stringify(this.jobs);
    const rawBefore = this.lastRaw;
    const result = fn();
    const after = JSON.stringify(this.jobs);
    if (after !== before) {
      try {
        this.env.storage.setItem(STORAGE_KEY, after);
        this.lastRaw = after;
      } catch {
        this.jobs = parseJobs(rawBefore);
        this.lastRaw = rawBefore;
        throw new BackgroundError("ERR_BACKGROUND_BACKEND");
      }
    }
    return result;
  }

  private end(key: string, state: WorkState): void {
    if (key.startsWith(WORK_PREFIX)) {
      const job = this.jobs[key];
      if (job === undefined) return;
      job.state = state;
      job.queue = [];
      delete job.startedMs;
      return;
    }
    delete this.jobs[key];
  }

  private cancelKey(key: string): boolean {
    const job = this.jobs[key];
    if (job === undefined || !isLive(job)) return false;
    for (const [id, run] of this.runs) {
      if (run.key === key) this.runs.delete(id);
    }
    this.end(key, "cancelled");
    return true;
  }

  private put(key: string, spec: Spec): void {
    for (const [id, run] of this.runs) {
      if (run.key === key) this.runs.delete(id);
    }
    this.jobs[key] = {
      spec,
      state: "scheduled",
      dueMs: this.env.now() + spec.delayMs,
      attempts: 0,
      queue: [],
      generation: this.newGeneration(),
    };
  }

  private settle(run: Run, outcome: Outcome, now: number): void {
    const job = this.jobs[run.key];
    if (job === undefined || job.generation !== run.generation || job.state === "cancelled") return;
    const periodic = job.spec.periodMs !== null;
    if (outcome === "retry") {
      job.attempts += 1;
      job.dueMs = now + backoffAfter(job.spec, job.attempts);
      job.state = "scheduled";
      delete job.startedMs;
      return;
    }
    if (periodic) {
      job.attempts = 0;
      job.state = "scheduled";
      delete job.startedMs;
      return;
    }
    if (outcome === "success") {
      if (job.queue.length > 0) {
        const next = job.queue.shift() as Spec;
        job.spec = next;
        job.dueMs = now + next.delayMs;
        job.attempts = 0;
        job.state = "scheduled";
        job.generation = this.newGeneration();
        delete job.startedMs;
        return;
      }
      this.end(run.key, "succeeded");
      return;
    }
    this.end(run.key, "failed");
  }

  private hasRun(key: string): boolean {
    for (const run of this.runs.values()) {
      if (run.key === key) return true;
    }
    return false;
  }

  private canDeliver(key: string): boolean {
    return this.onTask !== null || (key.startsWith(WORK_PREFIX) && this.worker !== null);
  }

  private expireRuns(now: number, timeouts: Array<{ event: TaskEvent; byWorker: boolean }>): void {
    for (const [id, run] of [...this.runs]) {
      if (run.deadlineMs > now) continue;
      this.runs.delete(id);
      this.settle(run, "timedOut", now);
      timeouts.push({ event: { ...run.event, timedOut: true }, byWorker: run.byWorker });
    }
  }

  private recoverStale(now: number): void {
    for (const [key, job] of Object.entries(this.jobs)) {
      if (job.state !== "running" || this.hasRun(key)) continue;
      if (now < this.abandonedAt(job)) continue;
      job.state = "scheduled";
      delete job.startedMs;
    }
  }

  private abandonedAt(job: Job): number {
    return (job.startedMs ?? 0) + this.env.runTimeoutMs + LONGEST_SLEEP_MS;
  }

  private startDue(now: number, claimed: Run[]): void {
    const due = Object.entries(this.jobs)
      .filter(([key, job]) => job.state === "scheduled" && this.canDeliver(key) && now >= job.dueMs)
      .sort((a, b) => a[1].dueMs - b[1].dueMs || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    for (const [key, job] of due) {
      if (job.spec.periodMs !== null) {
        const period = job.spec.periodMs;
        const missed = Math.floor(Math.max(now - job.dueMs, 0) / period);
        job.dueMs = job.dueMs + period * (missed + 1);
      }
      if (key.startsWith(WORK_PREFIX) || job.spec.periodMs === null) {
        job.state = "running";
        job.startedMs = now;
      }
      claimed.push({
        id: this.nextRunId++,
        key,
        generation: job.generation,
        event: { taskId: job.spec.eventId, timedOut: false, input: { ...job.spec.input } },
        byWorker: key.startsWith(WORK_PREFIX) && this.worker !== null,
        deadlineMs: now + this.env.runTimeoutMs,
      });
    }
  }

  private nextDelay(): number | null {
    const now = this.env.now();
    let next: number | null = null;
    for (const [key, job] of Object.entries(this.jobs)) {
      if (job.state === "scheduled" && this.canDeliver(key)) {
        next = next === null ? job.dueMs : Math.min(next, job.dueMs);
      } else if (job.state === "running" && !this.hasRun(key)) {
        const at = this.abandonedAt(job);
        next = next === null ? at : Math.min(next, at);
      }
    }
    for (const run of this.runs.values()) {
      next = next === null ? run.deadlineMs : Math.min(next, run.deadlineMs);
    }
    if (next === null) return null;
    return Math.min(Math.max(next - now, SHORTEST_SLEEP_MS), LONGEST_SLEEP_MS);
  }

  private clearTimer(): void {
    if (this.timer === null) return;
    this.env.clearTimeout(this.timer);
    this.timer = null;
  }

  private schedule(): void {
    if (this.ticking) return;
    this.clearTimer();
    this.refresh();
    const next = this.nextDelay();
    if (next === null) return;
    const delay = this.stalled ? LONGEST_SLEEP_MS : next;
    this.timer = this.env.setTimeout(() => {
      this.timer = null;
      this.kick();
    }, delay);
  }

  private kick(): void {
    if (this.ticking) {
      this.again = true;
      return;
    }
    if (this.onTask === null && this.worker === null) {
      this.schedule();
      return;
    }
    this.ticking = true;
    void this.loop();
  }

  private async loop(): Promise<void> {
    try {
      do {
        this.again = false;
        this.stalled = false;
        try {
          await this.tickOnce();
        } catch (error: unknown) {
          console.error(`[nsh-background] the web scheduler failed: ${String(error)}`);
          this.stalled = true;
          break;
        }
      } while (this.again);
    } finally {
      this.ticking = false;
      this.schedule();
    }
  }

  private async tickOnce(): Promise<void> {
    if (this.onTask === null && this.worker === null) return;
    const claimed: Run[] = [];
    const timeouts: Array<{ event: TaskEvent; byWorker: boolean }> = [];
    const claim = (): void => {
      this.update(() => {
        const now = this.env.now();
        this.expireRuns(now, timeouts);
        this.recoverStale(now);
        this.startDue(now, claimed);
      });
      for (const run of claimed) this.runs.set(run.id, run);
    };
    let acquired = true;
    const locks = this.env.locks;
    if (locks !== null) {
      await locks.request(TICK_LOCK, { ifAvailable: true }, async (lock) => {
        if (lock === null) {
          acquired = false;
          return;
        }
        claim();
      });
    } else {
      claim();
    }
    if (!acquired) return;
    for (const notice of timeouts) this.notifyTimeout(notice.event, notice.byWorker);
    for (const run of claimed) {
      if (!this.runs.has(run.id)) continue;
      this.deliver(run);
    }
  }

  private deliver(run: Run): void {
    const listener = run.byWorker ? this.worker : this.onTask;
    if (listener === null) return;
    try {
      listener(run.event);
    } catch (error: unknown) {
      console.error(`[nsh-background] a task handler failed: ${String(error)}`);
      this.update(() => {
        if (!this.runs.delete(run.id)) return;
        this.settle(run, "failure", this.env.now());
      });
    }
  }

  private notifyTimeout(event: TaskEvent, byWorker: boolean): void {
    const listener = byWorker ? this.worker : this.onTask;
    if (listener === null) return;
    try {
      listener(event);
    } catch (error: unknown) {
      console.error(`[nsh-background] a timeout handler failed: ${String(error)}`);
    }
  }

  private finishRun(taskId: string, result: TaskResult): void {
    if (result === "pending") return;
    const outcome: Outcome = result === "retry" ? "retry" : result === "failure" ? "failure" : "success";
    const now = this.env.now();
    this.update(() => {
      for (const [id, run] of this.runs) {
        if (run.event.taskId !== taskId) continue;
        this.runs.delete(id);
        this.settle(run, outcome, now);
        return;
      }
    });
    this.kick();
  }

  async status(): Promise<Status> {
    return "restricted";
  }

  async configure(config: FetchConfig, onTask: (event: TaskEvent) => void): Promise<Status> {
    this.config = { ...config };
    this.onTask = onTask;
    this.kick();
    return "restricted";
  }

  async start(): Promise<Status> {
    if (this.config === null) throw new BackgroundError("ERR_BACKGROUND_NOT_CONFIGURED");
    const spec = fetchSpec(this.config);
    this.update(() => this.put(FETCH_KEY, spec));
    this.kick();
    return "restricted";
  }

  async stop(taskId?: string | null): Promise<boolean> {
    const stopped = this.update(() => {
      const keys =
        taskId === undefined || taskId === null
          ? Object.keys(this.jobs)
          : [taskId === FETCH_TASK_ID ? FETCH_KEY : `${TASK_PREFIX}${taskId}`];
      let any = false;
      for (const key of keys) any = this.cancelKey(key) || any;
      return any;
    });
    this.schedule();
    return stopped;
  }

  async scheduleTask(config: TaskConfig): Promise<boolean> {
    const spec = taskSpec(config);
    this.update(() => this.put(`${TASK_PREFIX}${config.taskId}`, spec));
    this.kick();
    return true;
  }

  async finish(taskId: string): Promise<void> {
    this.finishRun(taskId, "success");
  }

  async finishWithResult(taskId: string, result: TaskResult): Promise<void> {
    this.finishRun(taskId, result);
  }

  async register(request: WorkRequest): Promise<void> {
    const spec = workSpec(request);
    this.update(() => {
      const key = `${WORK_PREFIX}${request.uniqueName}`;
      const existing = this.jobs[key];
      const live = existing !== undefined && isLive(existing);
      const policy =
        request.kind === "oneOff"
          ? request.existingWorkPolicy ?? "keep"
          : request.existingPeriodicWorkPolicy ?? "keep";
      if (!live || existing === undefined || policy === "replace") {
        this.put(key, spec);
        return;
      }
      if (policy === "keep") return;
      if (policy === "append") {
        existing.queue.push(spec);
        return;
      }
      existing.spec = spec;
    });
    this.kick();
  }

  async isScheduled(uniqueName: string): Promise<boolean> {
    this.refresh();
    const job = this.jobs[`${WORK_PREFIX}${uniqueName}`];
    return job !== undefined && isLive(job);
  }

  async workInfo(uniqueName: string): Promise<WorkInfo | null> {
    this.refresh();
    const job = this.jobs[`${WORK_PREFIX}${uniqueName}`];
    if (job === undefined) return null;
    return {
      uniqueName,
      state: job.state,
      isPeriodic: job.spec.periodMs !== null,
      taskName: job.spec.eventId,
      tags: [...job.spec.tags],
    };
  }

  async cancel(by: CancelBy): Promise<void> {
    this.update(() => {
      let keys: string[];
      if (by === "all") {
        keys = Object.keys(this.jobs).filter((key) => key.startsWith(WORK_PREFIX));
      } else if ("uniqueName" in by) {
        keys = [`${WORK_PREFIX}${by.uniqueName}`];
      } else {
        const tag = by.tag;
        keys = Object.entries(this.jobs)
          .filter(
            ([key, job]) =>
              key.startsWith(WORK_PREFIX) &&
              [job.spec, ...job.queue].some((spec) => spec.tags.includes(tag)),
          )
          .map(([key]) => key);
      }
      for (const key of keys) this.cancelKey(key);
    });
    this.schedule();
  }

  async execute(onWork: (event: TaskEvent) => void): Promise<void> {
    this.worker = onWork;
    this.kick();
  }

  async startForeground(_options: ForegroundOptions): Promise<void> {
    throw new BackgroundError("ERR_BACKGROUND_NOT_AVAILABLE");
  }

  async stopForeground(): Promise<void> {
    return;
  }

  async removePersistent(): Promise<void> {
    this.refresh();
    this.runs.clear();
    this.jobs = {};
    try {
      this.env.storage.removeItem(STORAGE_KEY);
      this.lastRaw = null;
    } catch {
      throw new BackgroundError("ERR_BACKGROUND_BACKEND");
    }
    this.schedule();
  }

  async launchedInBackground(): Promise<boolean> {
    return false;
  }

  async stayOpen(): Promise<void> {
    return;
  }
}

let shared: WebBackend | null = null;

export function webBackend(options?: WebBackendOptions): BackgroundBackend {
  if (options === undefined) {
    shared ??= new WebBackend(environment({}));
    return shared;
  }
  return new WebBackend(environment(options));
}
