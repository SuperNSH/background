import { open, test } from "nsh/test";

test("the demo queues and runs a task in the browser", async () => {
  const app = await open("../App.tsx", { clock: {} });
  await app.waitFor("text:scheduler restricted");
  await app.press("id:queue");
  await app.waitFor("text:demo-task runs in 2 seconds");
  await app.clock!.runFor(3000);
  await app.waitFor("text:demo-task ran");
});
