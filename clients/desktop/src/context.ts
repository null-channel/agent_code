// What the desktop parts share: the shell, the web app's services, what the shell reported
// at start, and the desktop's own preferences.

import { type ReadableStore, ValueStore } from "@agentcode/client";
import type { AppServices } from "@agentcode/web";
import type { Host } from "./host";
import type { LinkOpener } from "./links";
import type { StorageLike } from "./storage";

/** `desktop_info` (see `DesktopInfo` in src-tauri/src/commands.rs). */
export interface DesktopInfo {
  readonly version: string;
  readonly binary: { readonly path: string; readonly source: "bundled" | "path" } | null;
  readonly searched: readonly string[];
  readonly socket: string;
  readonly dataDir: string;
  /** Where tokens go: the credential store, or the private file when none answered in time. */
  readonly secretStore: "keychain" | "file" | "checking";
  readonly notificationClick: boolean;
}

/** The storage key of the notification preference. */
export const NOTIFICATIONS_KEY = "agentcode.desktop.notifications";

/** Desktop preferences, kept in the shell's settings. */
export interface DesktopPrefs {
  readonly notifications: boolean;
}

export class Prefs implements ReadableStore<DesktopPrefs> {
  private readonly value: ValueStore<DesktopPrefs>;

  constructor(private readonly storage: StorageLike) {
    this.value = new ValueStore<DesktopPrefs>({
      notifications: storage.getItem(NOTIFICATIONS_KEY) !== "off",
    });
  }

  readonly getSnapshot = (): DesktopPrefs => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  setNotifications(on: boolean): void {
    this.storage.setItem(NOTIFICATIONS_KEY, on ? "on" : "off");
    this.value.set({ ...this.getSnapshot(), notifications: on });
  }
}

export interface DesktopContext {
  readonly host: Host;
  readonly services: AppServices;
  readonly info: DesktopInfo;
  readonly prefs: Prefs;
  /** The app's settings, kept by the shell (the web app's storage). */
  readonly storage: StorageLike;
  /** Opens links from agent output through the shell, asking first when it says to. */
  readonly links: LinkOpener;
}
