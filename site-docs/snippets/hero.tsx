import { BackgroundFetch } from "nsh-background";
import { rustBackend } from "nsh-background/rust";

const background = new BackgroundFetch({ backend: rustBackend() });

export async function startRefresh(refresh: () => Promise<void>): Promise<void> {
  await background.configure({ minimumFetchIntervalMinutes: 15 }, async (taskId) => {
    await refresh();
    await background.finish(taskId);
  });
  await background.start();
}
