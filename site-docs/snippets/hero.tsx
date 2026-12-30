import { BackgroundFetch } from "nsh-background";

const background = new BackgroundFetch();

export async function startRefresh(refresh: () => Promise<void>): Promise<void> {
  await background.configure({ minimumFetchIntervalMinutes: 15 }, async (taskId) => {
    await refresh();
    await background.finish(taskId);
  });
  await background.start();
}
