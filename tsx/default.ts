import { platform as hostPlatform } from "nsh";
import type { BackgroundBackend } from "./backend";
import { rustBackend } from "./rust";
import { webBackend } from "./web";

export function defaultBackend(): BackgroundBackend {
  return hostPlatform.os === "web" ? webBackend() : rustBackend();
}
