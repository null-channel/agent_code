// Where the sidebar is: to the right of the main area (the default) or to its left. A
// choice that differs from the default is kept in the storage the app was given (this
// browser's local storage, or the desktop app's own).

import { type ReadableStore, ValueStore } from "@agentcode/client";

export type SidebarSide = "left" | "right";

export const DEFAULT_SIDEBAR_SIDE: SidebarSide = "right";
export const SIDEBAR_SIDE_KEY = "agentcode.web.sidebar.side";

export interface LayoutState {
  readonly sidebar: SidebarSide;
}

function isSide(v: unknown): v is SidebarSide {
  return v === "left" || v === "right";
}

export class LayoutStore implements ReadableStore<LayoutState> {
  private readonly value: ValueStore<LayoutState>;

  constructor(private readonly storage: Storage | null) {
    let stored: string | null = null;
    try {
      stored = storage?.getItem(SIDEBAR_SIDE_KEY) ?? null;
    } catch {
      stored = null;
    }
    this.value = new ValueStore<LayoutState>({
      sidebar: isSide(stored) ? stored : DEFAULT_SIDEBAR_SIDE,
    });
  }

  readonly getSnapshot = (): LayoutState => this.value.getSnapshot();
  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  setSidebar(side: SidebarSide): void {
    try {
      if (side === DEFAULT_SIDEBAR_SIDE) this.storage?.removeItem(SIDEBAR_SIDE_KEY);
      else this.storage?.setItem(SIDEBAR_SIDE_KEY, side);
    } catch {
      // Storage disabled: the choice lasts for this page.
    }
    this.value.set({ sidebar: side });
  }
}
