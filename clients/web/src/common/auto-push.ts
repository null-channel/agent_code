// Whether a new session starts with "Push after every turn" on: the last choice made in a
// session's Push menu, kept in this browser. Read where a session is created (its
// `config.auto_push`), written where the setting is changed.

const KEY = "agentcode.web.autoPush";

/** True when the last choice was on. Off when nothing was chosen or storage is unavailable. */
export function autoPushDefault(storage: Storage | null): boolean {
  try {
    return storage?.getItem(KEY) === "true";
  } catch {
    return false;
  }
}

/** Remembers the choice for the sessions started after it. */
export function rememberAutoPush(storage: Storage | null, on: boolean): void {
  try {
    if (on) storage?.setItem(KEY, "true");
    else storage?.removeItem(KEY);
  } catch {
    // Storage can be unavailable; the choice then lasts for this session only.
  }
}
