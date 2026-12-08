// Whether "Create GitHub repository" starts checked in the new-project form: the last choice
// made there, kept in this browser. Off until someone checks it, so that nothing is created
// on an account by a form that was only filled in.

const KEY = "agentcode.web.createRepo";

/** True when the last choice was on. Off when nothing was chosen or storage is unavailable. */
export function createRepoDefault(storage: Storage | null): boolean {
  try {
    return storage?.getItem(KEY) === "true";
  } catch {
    return false;
  }
}

/** Remembers the choice for the next new project. */
export function rememberCreateRepo(storage: Storage | null, on: boolean): void {
  try {
    if (on) storage?.setItem(KEY, "true");
    else storage?.removeItem(KEY);
  } catch {
    // Storage can be unavailable; the choice then lasts for this form only.
  }
}

/** The browser's storage, or null where there is none. */
export function browserStorage(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}
