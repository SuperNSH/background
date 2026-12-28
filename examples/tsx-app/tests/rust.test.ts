import { expect, test } from "nsh/test";
import { BackgroundFetch, Workmanager } from "nsh-background";
import { rustBackend } from "nsh-background/rust";

test("the crate takes work with input data and stops without leaving a read waiting", async () => {
  const backend = rustBackend();
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });

  await fetch.configure({}, () => {});
  await work.registerOneOffTask("rust-input", "task", {
    input: { count: 1, label: "x", on: true },
    initialDelayMs: 3_600_000,
  });
  expect(await work.isScheduledByUniqueName("rust-input")).toBe(true);

  await work.cancelAll();
  expect(typeof (await fetch.stop())).toBe("boolean");
});

test("work input that is not flat is refused by the crate", async () => {
  const work = new Workmanager({ backend: rustBackend() });
  const nested = { deep: [1] } as unknown as Record<string, number>;
  await expect(work.registerOneOffTask("rust-nested", "task", { input: nested })).rejects.toMatchObject({
    code: "ERR_BACKGROUND_INVALID_ARGUMENT",
  });
});

const within = <T>(run: (resolve: (value: T) => void) => void) =>
  new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("no event in 10 seconds")), 10_000);
    run((value) => {
      clearTimeout(timer);
      resolve(value);
    });
  });

test("work registered after stop() is still delivered, with its input", async () => {
  const backend = rustBackend();
  const fetch = new BackgroundFetch({ backend });
  const work = new Workmanager({ backend });
  let deliver: (value: unknown) => void = () => {};

  await fetch.configure({}, (taskId, event) => {
    deliver({ taskId, input: event.input });
    void fetch.finish(taskId);
  });
  await fetch.stop();
  const delivered = within<unknown>((resolve) => {
    deliver = resolve;
  });
  await work.registerOneOffTask("rust-after-stop", "after-stop", { initialDelayMs: 50, input: { count: 1 } });
  expect(await delivered).toEqual({ taskId: "after-stop", input: { count: 1 } });
});

test("a work handler's result finishes the run", async () => {
  const backend = rustBackend();
  const work = new Workmanager({ backend });
  let deliver: (value: string) => void = () => {};

  await work.execute((event) => {
    deliver(event.taskId);
    return "success";
  });
  const delivered = within<string>((resolve) => {
    deliver = resolve;
  });
  await work.registerOneOffTask("rust-executed", "executed", { initialDelayMs: 50 });
  expect(await delivered).toBe("executed");
  let state: string | undefined;
  for (let tries = 0; tries < 100 && state !== "succeeded"; tries += 1) {
    await new Promise<void>((resolve) => setTimeout(resolve, 50));
    state = (await work.getWorkInfo("rust-executed"))?.state;
  }
  expect(state).toBe("succeeded");
});
