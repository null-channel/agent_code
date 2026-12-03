// The shell as the page sees it: commands, channels and events. Everything Tauri-specific in
// the TypeScript side is in `tauriHost` below; swapping the shell means writing another `Host`
// (see README, "Swapping the shell"). Tests use a fake one.

/** A channel the shell sends a stream of values on (a Tauri `Channel`). */
export interface HostChannel<T> {
  onmessage: (value: T) => void;
}

export interface Host {
  /** Calls a shell command. Rejects with the command's error text. */
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  /** Makes a channel to pass to a command; `onmessage` gets every value sent on it, in order. */
  channel<T>(onmessage: (value: T) => void): HostChannel<T>;
  /** Listens to a shell event. Resolves with a function that stops listening. */
  listen<T>(event: string, handler: (payload: T) => void): Promise<() => void>;
}

/** The text of a rejected command (Tauri rejects with the error's string). */
export function errorText(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}

/** Whether the page runs inside the Tauri shell. */
export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** The Tauri implementation. Loaded lazily so tests and the browser never import Tauri. */
export async function tauriHost(): Promise<Host> {
  const core = await import("@tauri-apps/api/core");
  const event = await import("@tauri-apps/api/event");
  return {
    invoke: (command, args) => core.invoke(command, args),
    channel: <T>(onmessage: (value: T) => void) => new core.Channel<T>(onmessage),
    listen: async <T>(name: string, handler: (payload: T) => void) => {
      const unlisten = await event.listen<T>(name, (e) => handler(e.payload));
      return unlisten;
    },
  };
}
