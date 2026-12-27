import { mount, signal, Text, View } from "nsh";
import { asBackgroundError, BackgroundFetch, Workmanager } from "nsh-background";
import { rustBackend } from "nsh-background/rust";

const backend = rustBackend();
const fetch = new BackgroundFetch({ backend });
const work = new Workmanager({ backend });

const status = signal("checking");

fetch.status().then(
  (answer) => status.set(`scheduler ${answer}`),
  (error: unknown) => status.set(asBackgroundError(error).code),
);

function configure(onEvent: (taskId: string) => void): Promise<void> {
  const finishing = (taskId: string) => {
    onEvent(taskId);
    void fetch.finish(taskId);
  };
  return fetch.configure({ minimumFetchIntervalMinutes: 15 }, finishing).then(() => undefined);
}

function queueWork() {
  status.set("queueing a task");
  configure((taskId) => status.set(`${taskId} ran`))
    .then(() =>
      work.registerOneOffTask("demo-work", "demo-task", {
        input: { source: "demo", attempt: 1 },
        initialDelayMs: 2000,
      }),
    )
    .then(
      () => status.set("demo-task runs in 2 seconds"),
      (error: unknown) => status.set(asBackgroundError(error).code),
    );
}

function stop() {
  fetch.stop().then(
    (stopped) => status.set(stopped ? "stopped every task" : "nothing was running"),
    (error: unknown) => status.set(asBackgroundError(error).code),
  );
}

function App() {
  return (
    <View class="flex-1 gap-3 p-4">
      <Text testID="title" class="text-foreground">nsh-background</Text>
      <Text class="text-foreground">
        Schedules one task two seconds out on the real backend. The periodic fetch floors to the platform minimum.
      </Text>
      <Text testID="status" class="text-foreground">{status()}</Text>
      <Text testID="queue" role="button" onPress={queueWork} class="rounded-(--radius) bg-muted px-3 py-2">
        Queue a task
      </Text>
      <Text testID="stop" role="button" onPress={stop} class="rounded-(--radius) bg-muted px-3 py-2">
        Stop
      </Text>
    </View>
  );
}

mount(App);
