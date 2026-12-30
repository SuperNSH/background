import { expect, test } from "nsh/test";
import {
  BackgroundFetch,
  FETCH_TASK_ID,
  Workmanager,
  webBackend,
  type TaskEvent,
  type WebBackendOptions,
  type WebLocks,
  type WebStorage,
} from "nsh-background";

interface FakeTimer {
  id: number;
  at: number;
  callback: () => void;
}

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

function fakeWorld() {
  let now = 1_000_000;
  let nextId = 1;
  const timers = new Map<number, FakeTimer>();
  const values = new Map<string, string>();
  const storage: WebStorage = {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => {
      values.set(key, value);
    },
    removeItem: (key) => {
      values.delete(key);
    },
  };
  const options = (extra: WebBackendOptions = {}): WebBackendOptions => ({
    storage,
    now: () => now,
    setTimeout: (callback, ms) => {
      const id = nextId++;
      timers.set(id, { id, at: now + Math.max(ms, 0), callback });
      return id;
    },
    clearTimeout: (id) => {
      timers.delete(id);
    },
    locks: null,
    listen: () => {},
    ...extra,
  });
  const advance = async (ms: number): Promise<void> => {
    await flush();
    const target = now + ms;
    for (;;) {
      let next: FakeTimer | null = null;
      for (const timer of timers.values()) {
        if (timer.at > target) continue;
        if (next === null || timer.at < next.at || (timer.at === next.at && timer.id < next.id)) next = timer;
      }
      if (next === null) break;
      timers.delete(next.id);
      now = Math.max(now, next.at);
      next.callback();
      await flush();
    }
    now = target;
  };
  return {
    storage,
    values,
    options,
    advance,
    now: () => now,
    setNow: (value: number) => {
      now = value;
    },
  };
}

class FakeLocks implements WebLocks {
  private readonly held = new Set<string>();

  async request(
    name: string,
    options: { ifAvailable: boolean },
    callback: (lock: unknown | null) => void | Promise<void>,
  ): Promise<void> {
    if (this.held.has(name)) {
      if (options.ifAvailable) await callback(null);
      return;
    }
    this.held.add(name);
    try {
      await callback({ name });
    } finally {
      this.held.delete(name);
    }
  }
}

async function timerWorld() {
  const world = fakeWorld();
  const backend = webBackend(world.options());
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });
  const events: string[] = [];
  await fetch.configure({}, (taskId) => {
    events.push(taskId);
    void fetch.finish(taskId);
  });
  return { world, backend, fetch, work, events };
}

test("the web backend reports restricted and has no foreground service or background launch", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options());
  const fetch = new BackgroundFetch({ backend });
  expect(await fetch.status()).toBe("restricted");
  await expect(fetch.startForeground({ title: "Sync" })).rejects.toMatchObject({
    code: "ERR_BACKGROUND_NOT_AVAILABLE",
  });
  await fetch.stopForeground();
  await expect(fetch.launchedInBackground()).resolves.toBe(false);
  await fetch.stayOpen();
  expect(await fetch.configure({}, () => {})).toBe("restricted");
  expect(await fetch.start()).toBe("restricted");
});

test("finishing an unknown task id is a no-op", async () => {
  const world = fakeWorld();
  const fetch = new BackgroundFetch({ backend: webBackend(world.options()) });
  await fetch.finish("missing");
  await fetch.finishWithResult("missing", "failure");
  expect(await fetch.stop()).toBe(false);
});

test("a one-off web task fires after its delay with its input and finishes succeeded", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options());
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });
  const events: TaskEvent[] = [];
  await fetch.configure({}, (taskId, event) => {
    events.push({ taskId, timedOut: event.timedOut, input: event.input });
    void fetch.finish(taskId);
  });
  await work.registerOneOffTask("sync", "sync-task", {
    input: { attempt: 2, label: "x" },
    initialDelayMs: 2000,
  });
  expect(await work.isScheduledByUniqueName("sync")).toBe(true);
  expect((await work.getWorkInfo("sync"))?.state).toBe("scheduled");
  await world.advance(1999);
  expect(events).toEqual([]);
  await world.advance(1);
  expect(events).toEqual([{ taskId: "sync-task", timedOut: false, input: { attempt: 2, label: "x" } }]);
  expect((await work.getWorkInfo("sync"))?.state).toBe("succeeded");
  expect(await work.isScheduledByUniqueName("sync")).toBe(false);
});

test("work events go to execute's handler when one is registered", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options());
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });
  const fetched: string[] = [];
  const worked: string[] = [];
  await fetch.configure({}, (taskId) => fetched.push(taskId));
  await work.execute((event) => {
    worked.push(event.taskId);
    return "success";
  });
  await work.registerOneOffTask("worker", "worker-task", { initialDelayMs: 100 });
  await world.advance(100);
  expect(fetched).toEqual([]);
  expect(worked).toEqual(["worker-task"]);
  expect((await work.getWorkInfo("worker"))?.state).toBe("succeeded");
});

test("a failing work handler finishes the task as failed", async () => {
  const world = fakeWorld();
  const work = new Workmanager({ backend: webBackend(world.options()) });
  await work.execute(() => {
    throw new Error("boom");
  });
  await work.registerOneOffTask("bad", "bad-task", { initialDelayMs: 50 });
  await world.advance(50);
  expect((await work.getWorkInfo("bad"))?.state).toBe("failed");
});

test("a retry backs off exponentially and runs until it succeeds", async () => {
  const world = fakeWorld();
  const work = new Workmanager({ backend: webBackend(world.options()) });
  const runs: number[] = [];
  await work.execute(() => {
    runs.push(world.now());
    return runs.length < 3 ? "retry" : "success";
  });
  await work.registerOneOffTask("retry", "retry-task", { initialDelayMs: 100 });
  await world.advance(100);
  expect(runs).toHaveLength(1);
  expect((await work.getWorkInfo("retry"))?.state).toBe("scheduled");
  await world.advance(29_999);
  expect(runs).toHaveLength(1);
  await world.advance(1);
  expect(runs).toHaveLength(2);
  await world.advance(59_999);
  expect(runs).toHaveLength(2);
  await world.advance(1);
  expect(runs).toHaveLength(3);
  expect((await work.getWorkInfo("retry"))?.state).toBe("succeeded");
});

test("linear backoff grows by the configured delay and is floored at ten seconds", async () => {
  const world = fakeWorld();
  const work = new Workmanager({ backend: webBackend(world.options()) });
  let runs = 0;
  await work.execute(() => {
    runs += 1;
    return runs < 3 ? "retry" : "success";
  });
  await work.registerOneOffTask("linear", "linear-task", {
    initialDelayMs: 100,
    backoffPolicy: "linear",
    backoffPolicyDelayMs: 5000,
  });
  await world.advance(100);
  expect(runs).toBe(1);
  await world.advance(9999);
  expect(runs).toBe(1);
  await world.advance(1);
  expect(runs).toBe(2);
  await world.advance(19999);
  expect(runs).toBe(2);
  await world.advance(1);
  expect(runs).toBe(3);
});

test("periodic work repeats at its frequency and reports scheduled between runs", async () => {
  const world = fakeWorld();
  const work = new Workmanager({ backend: webBackend(world.options()) });
  const fired: string[] = [];
  await work.execute((event) => {
    fired.push(event.taskId);
    return "success";
  });
  await work.registerPeriodicTask("cleanup", "cleanup-task", { frequencyMs: 1000, initialDelayMs: 1000 });
  expect((await work.getWorkInfo("cleanup"))?.isPeriodic).toBe(true);
  await world.advance(1000);
  expect(fired).toEqual(["cleanup-task"]);
  expect((await work.getWorkInfo("cleanup"))?.state).toBe("scheduled");
  expect(await work.isScheduledByUniqueName("cleanup")).toBe(true);
  await world.advance(1000);
  expect(fired).toEqual(["cleanup-task", "cleanup-task"]);
});

test("keep leaves a live work record alone", async () => {
  const { world, work, events } = await timerWorld();
  await work.registerOneOffTask("keep", "first", { initialDelayMs: 1000 });
  await work.registerOneOffTask("keep", "second", { initialDelayMs: 1000, existingWorkPolicy: "keep" });
  expect((await work.getWorkInfo("keep"))?.taskName).toBe("first");
  await world.advance(1000);
  expect(events).toEqual(["first"]);
});

test("replace takes the name and the new delay", async () => {
  const { world, work, events } = await timerWorld();
  await work.registerOneOffTask("swap", "first", { initialDelayMs: 1000 });
  await world.advance(500);
  await work.registerOneOffTask("swap", "second", { initialDelayMs: 1000, existingWorkPolicy: "replace" });
  expect((await work.getWorkInfo("swap"))?.taskName).toBe("second");
  await world.advance(999);
  expect(events).toEqual([]);
  await world.advance(1);
  expect(events).toEqual(["second"]);
});

test("update swaps the request and keeps the scheduled time", async () => {
  const { world, work, events } = await timerWorld();
  await work.registerOneOffTask("change", "first", { initialDelayMs: 1000 });
  await world.advance(500);
  await work.registerOneOffTask("change", "second", { initialDelayMs: 5000, existingWorkPolicy: "update" });
  expect((await work.getWorkInfo("change"))?.taskName).toBe("second");
  await world.advance(500);
  expect(events).toEqual(["second"]);
});

test("append runs the new request after the first one finishes", async () => {
  const { world, work, events } = await timerWorld();
  await work.registerOneOffTask("chain", "first", { initialDelayMs: 1000 });
  await work.registerOneOffTask("chain", "second", { initialDelayMs: 500, existingWorkPolicy: "append" });
  await world.advance(1000);
  expect(events).toEqual(["first"]);
  expect((await work.getWorkInfo("chain"))?.state).toBe("scheduled");
  await world.advance(499);
  expect(events).toEqual(["first"]);
  await world.advance(1);
  expect(events).toEqual(["first", "second"]);
  expect((await work.getWorkInfo("chain"))?.state).toBe("succeeded");
});

test("cancelByUniqueName, cancelByTag and cancelAll cancel work records and timers", async () => {
  const { world, work, events } = await timerWorld();
  await work.registerOneOffTask("a", "a-task", { initialDelayMs: 1000, tag: "red" });
  await work.registerOneOffTask("b", "b-task", { initialDelayMs: 1000, tag: "blue" });
  await work.registerOneOffTask("c", "c-task", { initialDelayMs: 1000, tag: "red" });
  await work.cancelByUniqueName("b");
  expect(await work.isScheduledByUniqueName("b")).toBe(false);
  expect((await work.getWorkInfo("b"))?.state).toBe("cancelled");
  await work.cancelByTag("red");
  expect((await work.getWorkInfo("a"))?.state).toBe("cancelled");
  expect((await work.getWorkInfo("c"))?.state).toBe("cancelled");
  await work.registerOneOffTask("d", "d-task", { initialDelayMs: 1000 });
  await work.cancelAll();
  expect((await work.getWorkInfo("d"))?.state).toBe("cancelled");
  await world.advance(2000);
  expect(events).toEqual([]);
});

test("stop cancels one scheduled task by id, and fetch stop cancels everything", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options());
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });
  const events: string[] = [];
  await fetch.configure({ minimumFetchIntervalMinutes: 1 }, (taskId) => {
    events.push(taskId);
    void fetch.finish(taskId);
  });
  await fetch.scheduleTask({ taskId: "keep", delayMs: 2000 });
  await fetch.scheduleTask({ taskId: "drop", delayMs: 2000 });
  expect(await fetch.stop("drop")).toBe(true);
  expect(await fetch.stop("drop")).toBe(false);
  await fetch.start();
  await work.registerOneOffTask("later", "later-task", { initialDelayMs: 3000 });
  await world.advance(2000);
  expect(events).toEqual(["keep"]);
  expect(await fetch.stop()).toBe(true);
  expect(await fetch.stop()).toBe(false);
  expect((await work.getWorkInfo("later"))?.state).toBe("cancelled");
  await world.advance(60_000);
  expect(events).toEqual(["keep"]);
});

test("the fetch timer fires once per configured interval while the page is open", async () => {
  const world = fakeWorld();
  const fetch = new BackgroundFetch({ backend: webBackend(world.options()) });
  const events: string[] = [];
  await fetch.configure({ minimumFetchIntervalMinutes: 1 }, (taskId) => {
    events.push(taskId);
    void fetch.finish(taskId);
  });
  expect(await fetch.start()).toBe("restricted");
  await world.advance(59_999);
  expect(events).toEqual([]);
  await world.advance(1);
  expect(events).toEqual([FETCH_TASK_ID]);
  await world.advance(60_000);
  expect(events).toEqual([FETCH_TASK_ID, FETCH_TASK_ID]);
});

test("a pending work run times out once and notifies the timeout handler", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options({ runTimeoutMs: 1000 }));
  const work = new Workmanager({ backend });
  const worked: string[] = [];
  const expired: TaskEvent[] = [];
  await work.execute(
    (event) => {
      worked.push(event.taskId);
      return "pending";
    },
    (event) => {
      expired.push(event);
    },
  );
  await work.registerOneOffTask("slow", "slow-task", { initialDelayMs: 100 });
  await world.advance(100);
  expect(worked).toEqual(["slow-task"]);
  expect(expired).toEqual([]);
  await world.advance(999);
  expect(expired).toEqual([]);
  await world.advance(1);
  expect(expired).toEqual([{ taskId: "slow-task", timedOut: true, input: {} }]);
  expect((await work.getWorkInfo("slow"))?.state).toBe("failed");
});

test("a timed out periodic run is scheduled again", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options({ runTimeoutMs: 1000 }));
  const work = new Workmanager({ backend });
  const worked: string[] = [];
  const expired: TaskEvent[] = [];
  await work.execute(
    (event) => {
      worked.push(event.taskId);
      return "pending";
    },
    (event) => {
      expired.push(event);
    },
  );
  await work.registerPeriodicTask("beat", "beat-task", { frequencyMs: 5000, initialDelayMs: 1000 });
  await world.advance(1000);
  expect(worked).toEqual(["beat-task"]);
  await world.advance(1000);
  expect(expired).toEqual([{ taskId: "beat-task", timedOut: true, input: {} }]);
  expect((await work.getWorkInfo("beat"))?.state).toBe("scheduled");
  expect(await work.isScheduledByUniqueName("beat")).toBe(true);
  await world.advance(4000);
  expect(worked).toEqual(["beat-task", "beat-task"]);
});

test("a fetch run that is never finished times out through the fetch timeout handler", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options({ runTimeoutMs: 500 }));
  const fetch = new BackgroundFetch({ backend });
  const events: string[] = [];
  const timeouts: string[] = [];
  await fetch.configure(
    { minimumFetchIntervalMinutes: 1 },
    (taskId) => {
      events.push(taskId);
    },
    (taskId) => {
      timeouts.push(taskId);
    },
  );
  await fetch.start();
  await world.advance(60_000);
  expect(events).toEqual([FETCH_TASK_ID]);
  expect(timeouts).toEqual([]);
  await world.advance(500);
  expect(timeouts).toEqual([FETCH_TASK_ID]);
});

test("saved work survives a new backend on the same storage and resumes when the app is open again", async () => {
  const world = fakeWorld();
  const first = new Workmanager({ backend: webBackend(world.options()) });
  await first.registerOneOffTask("persist", "persist-task", { input: { keep: true }, initialDelayMs: 5000 });
  expect((await first.getWorkInfo("persist"))?.state).toBe("scheduled");
  await world.advance(2000);
  const second = webBackend(world.options());
  const fetch = new BackgroundFetch({ backend: second });
  const work = new Workmanager({ backend: second });
  const events: TaskEvent[] = [];
  await fetch.configure({}, (taskId, event) => {
    events.push({ taskId, timedOut: event.timedOut, input: event.input });
  });
  expect((await work.getWorkInfo("persist"))?.state).toBe("scheduled");
  await world.advance(2999);
  expect(events).toEqual([]);
  await world.advance(1);
  expect(events).toEqual([{ taskId: "persist-task", timedOut: false, input: { keep: true } }]);
  expect((await work.getWorkInfo("persist"))?.state).toBe("running");
  expect(await work.isScheduledByUniqueName("persist")).toBe(true);
  await fetch.finish("persist-task");
  expect((await work.getWorkInfo("persist"))?.state).toBe("succeeded");
  const third = new Workmanager({ backend: webBackend(world.options()) });
  expect((await third.getWorkInfo("persist"))?.state).toBe("succeeded");
});

test("two tabs sharing storage and Web Locks fire a due job once", async () => {
  const world = fakeWorld();
  const locks = new FakeLocks();
  let wakeB: () => void = () => {};
  const backendA = webBackend(world.options({ locks }));
  const backendB = webBackend(
    world.options({
      locks,
      listen: (wake) => {
        wakeB = wake;
      },
    }),
  );
  const fetchA = new BackgroundFetch({ backend: backendA });
  const fetchB = new BackgroundFetch({ backend: backendB });
  const workA = new Workmanager({ backend: backendA });
  const workB = new Workmanager({ backend: backendB });
  const events: string[] = [];
  await fetchA.configure({}, (taskId) => {
    events.push(`A:${taskId}`);
    void fetchA.finish(taskId);
  });
  await fetchB.configure({}, (taskId) => {
    events.push(`B:${taskId}`);
    void fetchB.finish(taskId);
  });
  await workA.registerOneOffTask("shared", "shared-task", { initialDelayMs: 1000 });
  wakeB();
  await flush();
  await world.advance(1000);
  expect(events).toEqual(["A:shared-task"]);
  expect((await workB.getWorkInfo("shared"))?.state).toBe("succeeded");
  expect((await workA.getWorkInfo("shared"))?.state).toBe("succeeded");
});

test("a job registered in one tab runs in a configured tab", async () => {
  const world = fakeWorld();
  let wakeB: () => void = () => {};
  const workA = new Workmanager({ backend: webBackend(world.options()) });
  const backendB = webBackend(
    world.options({
      listen: (wake) => {
        wakeB = wake;
      },
    }),
  );
  const fetchB = new BackgroundFetch({ backend: backendB });
  const events: string[] = [];
  await fetchB.configure({}, (taskId) => {
    events.push(taskId);
    void fetchB.finish(taskId);
  });
  await workA.registerOneOffTask("cross", "cross-task", { initialDelayMs: 2000 });
  wakeB();
  await flush();
  await world.advance(2000);
  expect(events).toEqual(["cross-task"]);
  expect((await workA.getWorkInfo("cross"))?.state).toBe("succeeded");
});

test("a run cut off by a reload runs again after its timeout", async () => {
  const world = fakeWorld();
  const closed = new Workmanager({
    backend: webBackend(world.options({ runTimeoutMs: 1000, setTimeout: () => 0, clearTimeout: () => {} })),
  });
  await closed.execute(() => "pending");
  await closed.registerOneOffTask("cut", "cut-task");
  await flush();
  expect((await closed.getWorkInfo("cut"))?.state).toBe("running");
  const reopened = new Workmanager({ backend: webBackend(world.options({ runTimeoutMs: 1000 })) });
  const runs: string[] = [];
  await reopened.execute((event) => {
    runs.push(event.taskId);
    return "success";
  });
  await world.advance(30_999);
  expect(runs).toEqual([]);
  await world.advance(1);
  expect(runs).toEqual(["cut-task"]);
  expect((await reopened.getWorkInfo("cut"))?.state).toBe("succeeded");
});

test("finishing a run does not revive work another tab cancelled", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options());
  const work = new Workmanager({ backend });
  await work.execute(() => "pending");
  await work.registerOneOffTask("shared", "shared-task");
  await flush();
  const other = new Workmanager({ backend: webBackend(world.options()) });
  await other.cancelByUniqueName("shared");
  await backend.finish("shared-task");
  expect((await work.getWorkInfo("shared"))?.state).toBe("cancelled");
});

test("becoming visible reconciles overdue jobs against absolute deadlines", async () => {
  const world = fakeWorld();
  let wake: () => void = () => {};
  const backend = webBackend(
    world.options({
      setTimeout: () => 7,
      clearTimeout: () => {},
      listen: (callback) => {
        wake = callback;
      },
    }),
  );
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });
  const events: string[] = [];
  await fetch.configure({}, (taskId) => {
    events.push(taskId);
    void fetch.finish(taskId);
  });
  await work.registerOneOffTask("late", "late-task", { initialDelayMs: 5000 });
  expect(events).toEqual([]);
  world.setNow(world.now() + 5000);
  wake();
  await flush();
  expect(events).toEqual(["late-task"]);
});

test("removePersistent clears saved work and stops timers", async () => {
  const world = fakeWorld();
  const backend = webBackend(world.options());
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });
  const events: string[] = [];
  await fetch.configure({ minimumFetchIntervalMinutes: 1 }, (taskId) => {
    events.push(taskId);
    void fetch.finish(taskId);
  });
  await fetch.start();
  await work.registerOneOffTask("gone", "gone-task", { initialDelayMs: 1000 });
  await fetch.removePersistent();
  expect(await work.getWorkInfo("gone")).toBeNull();
  expect(world.values.size).toBe(0);
  expect(await fetch.stop()).toBe(false);
  await world.advance(60_000);
  expect(events).toEqual([]);
});

test("a storage write failure rejects with ERR_BACKGROUND_BACKEND and keeps no job", async () => {
  const storage: WebStorage = {
    getItem: () => null,
    setItem: () => {
      throw new Error("full");
    },
    removeItem: () => {},
  };
  const backend = webBackend({
    storage,
    now: () => 0,
    setTimeout: () => 1,
    clearTimeout: () => {},
    locks: null,
    listen: () => {},
  });
  const work = new Workmanager({ backend });
  await expect(work.registerOneOffTask("full", "full-task")).rejects.toMatchObject({
    code: "ERR_BACKGROUND_BACKEND",
  });
  expect(await work.getWorkInfo("full")).toBeNull();
  expect(await work.isScheduledByUniqueName("full")).toBe(false);
});
