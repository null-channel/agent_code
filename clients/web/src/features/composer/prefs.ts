// Composer preferences and prompt history, kept in this browser's local storage only.
// Storage may be unavailable (private mode, a full quota); then nothing is kept.

const ENTER_KEY = "agentcode.web.composer.enter.v1";
const HISTORY_KEY = "agentcode.web.composer.history.v1";
const HISTORY_LIMIT = 100;

/** What Enter does: `send` (Shift+Enter makes a new line) or `newline` (Ctrl/Cmd+Enter sends). */
export type EnterMode = "send" | "newline";

function read(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Not kept; the setting still applies for this page.
  }
}

export function loadEnterMode(): EnterMode {
  return read(ENTER_KEY) === "newline" ? "newline" : "send";
}

export function saveEnterMode(mode: EnterMode): void {
  write(ENTER_KEY, mode);
}

/** Sent prompts, oldest first. */
export function loadHistory(): string[] {
  const raw = read(HISTORY_KEY);
  if (raw === null) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

/** Adds a sent prompt to the history (a repeat of the latest is not added twice). */
export function pushHistory(prompt: string): void {
  const text = prompt.trim();
  if (text === "") return;
  const list = loadHistory();
  if (list[list.length - 1] === text) return;
  list.push(text);
  write(HISTORY_KEY, JSON.stringify(list.slice(-HISTORY_LIMIT)));
}
