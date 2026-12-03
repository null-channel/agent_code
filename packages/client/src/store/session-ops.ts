// Immutable building blocks of the session reducer: each takes a view and returns a new
// one, or the same view when nothing changed. Derived fields are recomputed by the caller.

import type { AnyItem, Request, Turn, TurnId } from "@agentcode/protocol";
import type { ItemLocation, OrphanGroup, SessionView, TurnView } from "./session-view.js";
import { findItem, itemAt } from "./session-view.js";
import { share } from "./share.js";

/** True when timestamp `a` is not later than `b`. */
export function notLater(a: string, b: string): boolean {
  const ta = Date.parse(a);
  const tb = Date.parse(b);
  if (Number.isFinite(ta) && Number.isFinite(tb) && ta !== tb) return ta < tb;
  return a <= b;
}

function replaceAt<T>(list: readonly T[], index: number, value: T): T[] {
  const out = list.slice();
  out[index] = value;
  return out;
}

function insertAt<T>(list: readonly T[], index: number, value: T): T[] {
  const out = list.slice();
  out.splice(index, 0, value);
  return out;
}

function removeAt<T>(list: readonly T[], index: number): T[] {
  const out = list.slice();
  out.splice(index, 1);
  return out;
}

/** Index of the turn with this id, or -1. */
function turnIndex(view: SessionView, id: TurnId): number {
  for (let i = view.turns.length - 1; i >= 0; i--) {
    if (view.turns[i]?.turn.id === id) return i;
  }
  return -1;
}

/** Index of the orphan group of this turn, or -1. */
function orphanIndex(view: SessionView, id: TurnId): number {
  return view.orphans.findIndex((g) => g.turnId === id);
}

/** The held items of a turn (held or orphaned), oldest first. */
export function itemsOfTurn(view: SessionView, id: TurnId): readonly AnyItem[] {
  const t = turnIndex(view, id);
  if (t >= 0) return view.turns[t]?.items ?? [];
  const o = orphanIndex(view, id);
  return o >= 0 ? (view.orphans[o]?.items ?? []) : [];
}

/** Replaces the item list of a turn (held or orphaned). */
export function setItemsOfTurn(
  view: SessionView,
  id: TurnId,
  items: readonly AnyItem[],
): SessionView {
  const t = turnIndex(view, id);
  if (t >= 0) {
    const tv = view.turns[t] as TurnView;
    if (tv.items === items) return view;
    return { ...view, turns: replaceAt(view.turns, t, { turn: tv.turn, items }) };
  }
  const o = orphanIndex(view, id);
  if (o >= 0) {
    if (items.length === 0) return { ...view, orphans: removeAt(view.orphans, o) };
    return { ...view, orphans: replaceAt(view.orphans, o, { turnId: id, items }) };
  }
  if (items.length === 0) return view;
  const group: OrphanGroup = { turnId: id, items };
  const at = view.orphans.findIndex((g) => g.turnId > id);
  return {
    ...view,
    orphans: insertAt(view.orphans, at < 0 ? view.orphans.length : at, group),
  };
}

function setItemAt(view: SessionView, loc: ItemLocation, item: AnyItem): SessionView {
  if (loc.in === "turn") {
    const tv = view.turns[loc.group] as TurnView;
    const items = replaceAt(tv.items, loc.index, item);
    return { ...view, turns: replaceAt(view.turns, loc.group, { turn: tv.turn, items }) };
  }
  const g = view.orphans[loc.group] as OrphanGroup;
  const items = replaceAt(g.items, loc.index, item);
  return { ...view, orphans: replaceAt(view.orphans, loc.group, { turnId: g.turnId, items }) };
}

function removeItemAt(view: SessionView, loc: ItemLocation): SessionView {
  const groups = loc.in === "turn" ? view.turns : view.orphans;
  const group = groups[loc.group];
  if (group === undefined) return view;
  const id = "turn" in group ? group.turn.id : group.turnId;
  return setItemsOfTurn(view, id, removeAt(group.items, loc.index));
}

/** Replaces a held item with `f(item)`; unchanged when `f` returns undefined or the same. */
export function updateItem(
  view: SessionView,
  loc: ItemLocation,
  f: (item: AnyItem) => AnyItem | undefined,
): SessionView {
  const held = itemAt(view, loc);
  if (held === undefined) return view;
  const next = f(held);
  if (next === undefined) return view;
  const shared = share(held, next);
  return shared === held ? view : setItemAt(view, loc, shared);
}

/** Inserts or replaces an item. A new item goes last in its turn. */
export function upsertItem(view: SessionView, item: AnyItem): SessionView {
  const loc = findItem(view, item.id);
  if (loc !== undefined) {
    const held = itemAt(view, loc) as AnyItem;
    if (held.turn_id === item.turn_id) return updateItem(view, loc, () => item);
    const removed = removeItemAt(view, loc);
    return setItemsOfTurn(removed, item.turn_id, [...itemsOfTurn(removed, item.turn_id), item]);
  }
  return setItemsOfTurn(view, item.turn_id, [...itemsOfTurn(view, item.turn_id), item]);
}

/**
 * Inserts or replaces an in-progress item from `in_flight`. A new one goes after the held
 * items of its turn created no later than it, matching what live events would have given.
 */
export function insertInFlight(view: SessionView, item: AnyItem): SessionView {
  if (findItem(view, item.id) !== undefined) return upsertItem(view, item);
  const list = itemsOfTurn(view, item.turn_id);
  let pos = 0;
  for (let i = list.length - 1; i >= 0; i--) {
    const held = list[i];
    if (held !== undefined && notLater(held.created_at, item.created_at)) {
      pos = i + 1;
      break;
    }
  }
  return setItemsOfTurn(view, item.turn_id, insertAt(list, pos, item));
}

/** Inserts or replaces a turn, keeping `index` order. Orphaned items of the turn move in. */
export function upsertTurn(view: SessionView, turn: Turn): SessionView {
  let lo = 0;
  let hi = view.turns.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if ((view.turns[mid] as TurnView).turn.index < turn.index) lo = mid + 1;
    else hi = mid;
  }
  const existing = view.turns[lo];
  if (existing !== undefined && existing.turn.index === turn.index) {
    if (existing.turn.id === turn.id) {
      const shared = share(existing.turn, turn);
      if (shared === existing.turn) return view;
      return { ...view, turns: replaceAt(view.turns, lo, { turn: shared, items: existing.items }) };
    }
    // Another turn at this index: its items become orphans, as the Rust mirror keeps them.
    let next: SessionView = { ...view, turns: removeAt(view.turns, lo) };
    next = setItemsOfTurn(next, existing.turn.id, existing.items);
    return upsertTurn(next, turn);
  }
  const o = orphanIndex(view, turn.id);
  const items = o >= 0 ? (view.orphans[o] as OrphanGroup).items : [];
  const orphans = o >= 0 ? removeAt(view.orphans, o) : view.orphans;
  return { ...view, orphans, turns: insertAt(view.turns, lo, { turn, items }) };
}

/** Replaces a held turn's fields with `f(turn)`; unchanged when the turn is not held. */
export function updateTurn(view: SessionView, id: TurnId, f: (turn: Turn) => Turn): SessionView {
  const t = turnIndex(view, id);
  if (t < 0) return view;
  const tv = view.turns[t] as TurnView;
  const next = share(tv.turn, f(tv.turn));
  if (next === tv.turn) return view;
  return { ...view, turns: replaceAt(view.turns, t, { turn: next, items: tv.items }) };
}

/** Inserts or replaces a request, keeping first-arrival order. */
export function upsertRequest(view: SessionView, request: Request): SessionView {
  const i = view.requests.findIndex((r) => r.id === request.id);
  if (i < 0) return { ...view, requests: [...view.requests, request] };
  const held = view.requests[i] as Request;
  const shared = share(held, request);
  return shared === held ? view : { ...view, requests: replaceAt(view.requests, i, shared) };
}

/** Moves the cursor, and the session's `last_seq` with it. */
export function setCursor(view: SessionView, seq: number): SessionView {
  if (view.lastSeq === seq && (view.session === null || view.session.last_seq === seq)) {
    return view;
  }
  const session = view.session === null ? null : { ...view.session, last_seq: seq };
  return { ...view, lastSeq: seq, session };
}
