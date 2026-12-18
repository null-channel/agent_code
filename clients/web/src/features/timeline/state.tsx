// State the timeline keeps outside the session view: which parts the person opened, and
// items fetched in full (images whose data was left out). It lives above the virtualised
// list, so a row scrolled out of view and back keeps what was opened, and each row
// subscribes only to its own key: opening one tool call re-renders that tool call alone.

import type { Item, ItemId, SessionId } from "@agentcode/protocol";
import { createContext, useCallback, useContext, useSyncExternalStore } from "react";
import type { Call } from "../../extensions/types";

type Listener = () => void;

/** Open or closed by key, with a listener per key. */
export class ToggleStore {
  private readonly values = new Map<string, boolean>();
  private readonly listeners = new Map<string, Set<Listener>>();

  get(key: string, fallback: boolean): boolean {
    return this.values.get(key) ?? fallback;
  }

  set(key: string, value: boolean): void {
    if (this.values.get(key) === value) return;
    this.values.set(key, value);
    for (const l of this.listeners.get(key) ?? []) l();
  }

  subscribe(key: string, listener: Listener): () => void {
    let set = this.listeners.get(key);
    if (set === undefined) {
      set = new Set();
      this.listeners.set(key, set);
    }
    set.add(listener);
    return () => {
      set?.delete(listener);
      if (set?.size === 0) this.listeners.delete(key);
    };
  }
}

/** The state of fetching one item in full. */
export type FullItem =
  | { readonly state: "loading" }
  | { readonly state: "loaded"; readonly item: Item }
  | { readonly state: "failed" };

/** Items fetched in full with `session/item`, once each. */
export class FullItemStore {
  private readonly items = new Map<string, FullItem>();
  private readonly listeners = new Map<string, Set<Listener>>();

  constructor(
    private readonly call: Call,
    private readonly sessionId: SessionId,
  ) {}

  get(id: string): FullItem | undefined {
    return this.items.get(id);
  }

  /** Starts fetching the item unless it is loading or loaded. A failed fetch may be retried. */
  fetch(id: ItemId): void {
    const held = this.items.get(id);
    if (held !== undefined && held.state !== "failed") return;
    this.put(id, { state: "loading" });
    this.call("session/item", { session_id: this.sessionId, item_id: id }).then(
      (r) => this.put(id, { state: "loaded", item: r.item }),
      () => this.put(id, { state: "failed" }),
    );
  }

  subscribe(id: string, listener: Listener): () => void {
    let set = this.listeners.get(id);
    if (set === undefined) {
      set = new Set();
      this.listeners.set(id, set);
    }
    set.add(listener);
    return () => {
      set?.delete(listener);
    };
  }

  private put(id: string, value: FullItem): void {
    this.items.set(id, value);
    for (const l of this.listeners.get(id) ?? []) l();
  }
}

interface ItemState {
  readonly toggles: ToggleStore;
  readonly full: FullItemStore;
}

export const ItemContext = createContext<ItemState | null>(null);

function useItemState(): ItemState {
  const state = useContext(ItemContext);
  if (state === null) throw new Error("items must be inside an item view");
  return state;
}

export interface TimelineState extends ItemState {
  /** Shows or hides the items of an undone turn. */
  readonly setUndoneOpen: (turnId: string, open: boolean) => void;
  /** Loads the next page of older items (a no-op while one is loading). */
  readonly loadOlder: () => void;
}

export const TimelineContext = createContext<TimelineState | null>(null);

export function useTimelineState(): TimelineState {
  const state = useContext(TimelineContext);
  if (state === null) throw new Error("timeline parts must be inside the timeline");
  return state;
}

/** An open/closed toggle that survives the row being scrolled out of view. */
export function useToggle(key: string, fallback: boolean): [boolean, (open: boolean) => void] {
  const { toggles } = useItemState();
  const subscribe = useCallback((l: Listener) => toggles.subscribe(key, l), [toggles, key]);
  const value = useSyncExternalStore(subscribe, () => toggles.get(key, fallback));
  const set = useCallback((open: boolean) => toggles.set(key, open), [toggles, key]);
  return [value, set];
}

/** The item fetched in full, and a function that starts fetching it. */
export function useFullItem(id: ItemId): [FullItem | undefined, () => void] {
  const { full } = useItemState();
  const subscribe = useCallback((l: Listener) => full.subscribe(id, l), [full, id]);
  const value = useSyncExternalStore(subscribe, () => full.get(id));
  const fetch = useCallback(() => full.fetch(id), [full, id]);
  return [value, fetch];
}

/**
 * Counts row renders, for tests that check streaming re-renders only what changed. Off
 * unless a test sets `listener`.
 */
export const renderProbe: { listener: ((key: string) => void) | null } = { listener: null };
