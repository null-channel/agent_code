// The two switches of Settings > Keyboard, kept in the storage the app was given (this
// browser's local storage, or the desktop app's own): the Vim keys (on by default) and the
// list of what can follow a prefix key (off by default). Only a value that differs from the
// default is stored.

import { type ReadableStore, ValueStore } from "@agentcode/client";

export interface KeySettings {
  /** The Vim keys: modes, the bottom line, single-key commands. */
  readonly enabled: boolean;
  /** After a short pause on a prefix key, list what can follow it. */
  readonly whichKey: boolean;
}

export const KEYS_ENABLED_KEY = "agentcode.web.keys.enabled";
export const WHICH_KEY_KEY = "agentcode.web.keys.which-key";

function read(storage: Storage | null, key: string): string | null {
  try {
    return storage?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function write(storage: Storage | null, key: string, value: string | null): void {
  try {
    if (value === null) storage?.removeItem(key);
    else storage?.setItem(key, value);
  } catch {
    // Storage disabled: the choice lasts for this page.
  }
}

export class KeySettingsStore implements ReadableStore<KeySettings> {
  private readonly value: ValueStore<KeySettings>;

  constructor(private readonly storage: Storage | null) {
    this.value = new ValueStore<KeySettings>({
      enabled: read(storage, KEYS_ENABLED_KEY) !== "off",
      whichKey: read(storage, WHICH_KEY_KEY) === "on",
    });
  }

  readonly getSnapshot = (): KeySettings => this.value.getSnapshot();
  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  setEnabled(enabled: boolean): void {
    write(this.storage, KEYS_ENABLED_KEY, enabled ? null : "off");
    this.value.set({ ...this.getSnapshot(), enabled });
  }

  setWhichKey(whichKey: boolean): void {
    write(this.storage, WHICH_KEY_KEY, whichKey ? "on" : null);
    this.value.set({ ...this.getSnapshot(), whichKey });
  }
}
