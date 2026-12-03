export type BackgroundErrorCode =
  | "ERR_BACKGROUND_NOT_AVAILABLE"
  | "ERR_BACKGROUND_NOT_CONFIGURED"
  | "ERR_BACKGROUND_INVALID_ARGUMENT"
  | "ERR_BACKGROUND_BACKEND";

const MESSAGES: Record<BackgroundErrorCode, string> = {
  ERR_BACKGROUND_NOT_AVAILABLE: "Background execution is not available on this target.",
  ERR_BACKGROUND_NOT_CONFIGURED: "Configure the scheduler with a task handler before starting it.",
  ERR_BACKGROUND_INVALID_ARGUMENT: "An argument is empty or not allowed on this platform.",
  ERR_BACKGROUND_BACKEND: "The platform's background scheduler failed.",
};

const KNOWN = new Set<string>(Object.keys(MESSAGES));

export class BackgroundError extends Error {
  readonly code: BackgroundErrorCode;

  constructor(code: BackgroundErrorCode) {
    super(MESSAGES[code]);
    this.name = "BackgroundError";
    this.code = code;
  }
}

export function asBackgroundError(error: unknown): BackgroundError {
  if (error instanceof BackgroundError) return error;
  const raw = (error ?? {}) as { code?: unknown; message?: unknown };
  const code = typeof raw.code === "string" ? raw.code : "";
  const message = typeof raw.message === "string" ? raw.message : "";
  if (code === "ERR_NSH_HOST_ERROR") {
    const named = /^(ERR_BACKGROUND_[A-Z_]+): /.exec(message)?.[1];
    return named !== undefined && KNOWN.has(named)
      ? new BackgroundError(named as BackgroundErrorCode)
      : new BackgroundError("ERR_BACKGROUND_BACKEND");
  }
  return KNOWN.has(code)
    ? new BackgroundError(code as BackgroundErrorCode)
    : new BackgroundError("ERR_BACKGROUND_BACKEND");
}
