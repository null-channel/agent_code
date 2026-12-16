// Where the sidebar is: to the right of the main area (the default) or to its left. A
// choice that differs from the default is kept in the storage the app was given (this
// browser's local storage, or the desktop app's own).

import { type ReadableStore, ValueStore } from "@agentcode/client";

export type SidebarSide = "left" | "right";

export const DEFAULT_SIDEBAR_SIDE: SidebarSide = "right";
export const SIDEBAR_SIDE_KEY = "agentcode.web.sidebar.side";

export type PanelSize =
  | "sidebar"
  | "changesWidth"
  | "changesHeight"
  | "composer"
  | "settings"
  | "turns";

const BARS_KEY = "agentcode.web.sidebar.bars.v1";
function restoredBars(raw: string | null): string[] {
  if (raw === null) return ["projects"];
  try {
    const list: unknown = JSON.parse(raw);
    if (Array.isArray(list) && list.every((id) => typeof id === "string"))
      return [...new Set<string>(list)].slice(-2);
  } catch {
    // Ignore an invalid preference.
  }
  return ["projects"];
}

export interface LayoutState {
  /** Oldest first. Opening a third section closes the oldest. */
  readonly bars: readonly string[];
  readonly sidebar: SidebarSide;
  readonly sidebarVisible: boolean;
  /** Null follows the screen width until the user chooses. */
  readonly changesVisible: boolean | null;
}

function isSide(v: unknown): v is SidebarSide {
  return v === "left" || v === "right";
}

export class LayoutStore implements ReadableStore<LayoutState> {
  private readonly value: ValueStore<LayoutState>;

  private readonly sizes = new Map<PanelSize, number | null>();

  constructor(private readonly storage: Storage | null) {
    const side = this.read(SIDEBAR_SIDE_KEY);
    const changes = this.read("agentcode.web.changes.visible");
    this.value = new ValueStore<LayoutState>({
      bars: restoredBars(this.read(BARS_KEY)),
      sidebar: isSide(side) ? side : DEFAULT_SIDEBAR_SIDE,
      sidebarVisible: this.read("agentcode.web.sidebar.visible") !== "false",
      changesVisible: changes === "true" || changes === "false" ? changes === "true" : null,
    });
  }

  private read(key: string): string | null {
    try {
      return this.storage?.getItem(key) ?? null;
    } catch {
      return null;
    }
  }

  readonly getSnapshot = (): LayoutState => this.value.getSnapshot();
  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  setBar(id: string, open: boolean): void {
    const state = this.getSnapshot();
    if (state.bars.includes(id) === open) return;
    const bars = open ? [...state.bars, id].slice(-2) : state.bars.filter((b) => b !== id);
    this.save(BARS_KEY, JSON.stringify(bars));
    this.value.set({ ...state, bars });
  }

  setSidebar(side: SidebarSide): void {
    this.save(SIDEBAR_SIDE_KEY, side === DEFAULT_SIDEBAR_SIDE ? null : side);
    this.value.set({ ...this.getSnapshot(), sidebar: side });
  }

  setSidebarVisible(visible: boolean): void {
    this.save("agentcode.web.sidebar.visible", visible ? null : "false");
    this.value.set({ ...this.getSnapshot(), sidebarVisible: visible });
  }

  setChangesVisible(visible: boolean): void {
    this.save("agentcode.web.changes.visible", String(visible));
    this.value.set({ ...this.getSnapshot(), changesVisible: visible });
  }

  panelSize(panel: PanelSize): number | null {
    if (this.sizes.has(panel)) return this.sizes.get(panel) ?? null;
    const value = Number(this.read(`agentcode.web.panel.${panel}`));
    return value > 0 && value < 100 ? value : null;
  }

  setPanelSize(panel: PanelSize, percent: number | null): void {
    this.sizes.set(panel, percent);
    this.save(`agentcode.web.panel.${panel}`, percent === null ? null : String(percent));
  }

  private save(key: string, value: string | null): void {
    try {
      if (value === null) this.storage?.removeItem(key);
      else this.storage?.setItem(key, value);
    } catch {
      // Storage disabled: the choice lasts for this page.
    }
  }
}
