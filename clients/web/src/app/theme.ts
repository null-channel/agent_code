// Light and dark themes. The default follows the system (`prefers-color-scheme`); a manual
// choice overrides it and is kept in local storage. The resolved theme is applied as the
// `dark` class and `data-theme` on the root element.

import { type ReadableStore, ValueStore } from "@agentcode/client";

/** What the person chose. */
export type ThemePreference = "system" | "light" | "dark";

/** The theme in effect. */
export type ResolvedTheme = "light" | "dark";

export interface ThemeState {
  readonly preference: ThemePreference;
  readonly resolved: ResolvedTheme;
}

const STORAGE_KEY = "agentcode.web.theme";
const QUERY = "(prefers-color-scheme: dark)";

function isPreference(v: unknown): v is ThemePreference {
  return v === "system" || v === "light" || v === "dark";
}

/** The theme store. `apply` writes the resolved theme to the document. */
export class ThemeStore implements ReadableStore<ThemeState> {
  private readonly value: ValueStore<ThemeState>;
  private readonly media: MediaQueryList | null;
  private readonly onMedia = () => this.refresh();

  constructor(
    private readonly storage: Storage | null,
    private readonly root: HTMLElement | null,
    matchMedia: ((query: string) => MediaQueryList) | null,
  ) {
    let stored: string | null = null;
    try {
      stored = storage?.getItem(STORAGE_KEY) ?? null;
    } catch {
      stored = null;
    }
    const preference = isPreference(stored) ? stored : "system";
    this.media = matchMedia?.(QUERY) ?? null;
    this.media?.addEventListener?.("change", this.onMedia);
    this.value = new ValueStore<ThemeState>({ preference, resolved: this.resolve(preference) });
    this.apply();
  }

  readonly getSnapshot = (): ThemeState => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  /** Sets the preference and applies it. */
  set(preference: ThemePreference): void {
    try {
      if (preference === "system") this.storage?.removeItem(STORAGE_KEY);
      else this.storage?.setItem(STORAGE_KEY, preference);
    } catch {
      // Storage disabled: the choice lasts for this page.
    }
    this.value.set({ preference, resolved: this.resolve(preference) });
    this.apply();
  }

  /** Stops following the system setting. */
  dispose(): void {
    this.media?.removeEventListener?.("change", this.onMedia);
  }

  private refresh(): void {
    const { preference } = this.getSnapshot();
    const resolved = this.resolve(preference);
    if (resolved !== this.getSnapshot().resolved) {
      this.value.set({ preference, resolved });
      this.apply();
    }
  }

  private resolve(preference: ThemePreference): ResolvedTheme {
    if (preference !== "system") return preference;
    return this.media?.matches === true ? "dark" : "light";
  }

  private apply(): void {
    const root = this.root;
    if (root === null) return;
    const { resolved } = this.getSnapshot();
    root.classList.toggle("dark", resolved === "dark");
    root.dataset.theme = resolved;
  }
}
