---
title: Delayed Task Screen
summary: A screen that schedules a one-off task and shows when it fires.
---

## Complete screen

Keep the app open. The task fires about two seconds after you press the button, on native targets and on the web, where `webBackend()` runs it in the page.

```tsx
import { mount, signal, Text, View } from "nsh";
import { asBackgroundError, BackgroundFetch, Workmanager } from "nsh-background";

const background = new BackgroundFetch();
const work = new Workmanager();
const status = signal("Idle");

async function schedule(): Promise<void> {
  try {
    await background.configure({}, (taskId) => status.set(`Ran ${taskId}`));
    await work.registerOneOffTask("demo-work", "demo-task", { initialDelayMs: 2000 });
    status.set("Scheduled");
  } catch (error) {
    status.set(asBackgroundError(error).code);
  }
}

function App() {
  return (
    <View class="flex-1 gap-3 p-4">
      <Text class="text-foreground">{status()}</Text>
      <Text role="button" onPress={schedule}>Run in two seconds</Text>
    </View>
  );
}

mount(App);
```

The repository has a fuller [TSX demo](https://github.com/SuperNSH/background/blob/master/examples/demo/App.tsx) and a [Rust app](https://github.com/SuperNSH/background/blob/master/examples/rust-app/src/lib.rs).
