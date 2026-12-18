// The timeline as a flat list of rows for the virtualised list: a header per turn, the
// top-level items of the turn (each carrying the items produced inside it and the request
// records about it), request records not tied to a held item, and a closing line for a turn
// that ended badly.
//
// Rows are rebuilt from the session view whenever it changes, but only for the turns that
// changed: the view keeps an unchanged turn's identity, so `RowBuilder` reuses its rows as
// they were. Inside a changed turn, a row whose content is unchanged keeps its identity, so
// the memoised row components skip it. A delta to one item therefore re-renders that item
// alone, however long the session.

import { type SessionView, type TurnView, withSubagentActivity } from "@agentcode/client";
import type { AnyItem, Request, Turn, TurnId } from "@agentcode/protocol";

/** An item with the items produced inside it (`parent_id`), recursively. */
export interface ItemNode {
  readonly item: AnyItem;
  readonly children: readonly ItemNode[];
  /** Requests about this item (`request.item_id`), in arrival order. */
  readonly requests: readonly Request[];
}

export type Row =
  /** Nothing yet. */
  | { readonly type: "empty"; readonly key: "empty" }
  /** Items of a turn that is not held (older than the window). */
  | { readonly type: "orphans"; readonly key: string; readonly turnId: TurnId }
  | {
      readonly type: "turn";
      readonly key: string;
      readonly turn: Turn;
      /** For an undone turn: whether its items are shown. Always true for other turns. */
      readonly open: boolean;
      /** Top-level items held for the turn. */
      readonly count: number;
    }
  | {
      readonly type: "item";
      readonly key: string;
      readonly node: ItemNode;
      readonly undone: boolean;
    }
  | { readonly type: "request"; readonly key: string; readonly request: Request }
  | { readonly type: "turn-end"; readonly key: string; readonly turn: Turn };

/** True for a turn that was undone by a revert. */
export function isUndone(turn: Turn): boolean {
  return turn.rewound_at !== undefined && turn.rewound_at !== null;
}

/** Stop reasons worth a closing line even when the turn completed. */
const NOTABLE_STOPS = new Set(["max_turns", "refusal"]);

/**
 * True for a turn that says how it ended: failed, interrupted, a status this version does
 * not know, or a completed turn that stopped early (turn limit, refusal).
 */
export function endsBadly(turn: Turn): boolean {
  if (turn.status === "running") return false;
  if (turn.status === "completed") {
    return turn.stop_reason !== undefined && NOTABLE_STOPS.has(turn.stop_reason);
  }
  return true;
}

/** Requests by the item they are about, and requests about no item by turn. */
interface RequestIndex {
  readonly source: readonly Request[];
  readonly byItem: ReadonlyMap<string, readonly Request[]>;
  readonly byTurn: ReadonlyMap<string, readonly Request[]>;
}

function indexRequests(requests: readonly Request[]): RequestIndex {
  const byItem = new Map<string, Request[]>();
  const byTurn = new Map<string, Request[]>();
  for (const r of requests) {
    if (r.item_id !== undefined && r.item_id !== null) push(byItem, r.item_id, r);
    else push(byTurn, r.turn_id ?? "", r);
  }
  return { source: requests, byItem, byTurn };
}

interface TurnEntry {
  readonly view: TurnView;
  readonly requests: RequestIndex;
  readonly open: boolean;
  readonly rows: readonly Row[];
}

/** Builds rows from views, reusing the rows of unchanged turns and unchanged items. */
export class RowBuilder {
  private turns = new Map<string, TurnEntry>();
  private orphanRows = new Map<string, Row>();
  private looseRows = new Map<string, Row>();
  private requests: RequestIndex | null = null;
  private last: { view: SessionView; open: ReadonlySet<string>; rows: Row[] } | null = null;

  /** The rows of `view`. `openUndone` holds the ids of undone turns the person opened. */
  build(view: SessionView, openUndone: ReadonlySet<string>): Row[] {
    const last = this.last;
    if (
      last !== null &&
      last.open === openUndone &&
      last.view.turns === view.turns &&
      last.view.orphans === view.orphans &&
      last.view.requests === view.requests
    ) {
      return last.rows;
    }
    if (this.requests === null || this.requests.source !== view.requests) {
      this.requests = indexRequests(view.requests);
    }
    const requests = this.requests;
    const rows: Row[] = [];

    // Items whose turn is not held: oldest first, before the held turns.
    const orphanRows = new Map<string, Row>();
    for (const g of view.orphans) {
      const fresh: Row[] = [{ type: "orphans", key: `orphans:${g.turnId}`, turnId: g.turnId }];
      for (const node of tree(withSubagentActivity(g.items), requests.byItem)) {
        fresh.push({ type: "item", key: node.item.id, node, undone: false });
      }
      for (const row of fresh) {
        const kept = keep(this.orphanRows.get(row.key), row);
        orphanRows.set(kept.key, kept);
        rows.push(kept);
      }
    }
    this.orphanRows = orphanRows;

    const turns = new Map<string, TurnEntry>();
    for (const tv of view.turns) {
      const id = tv.turn.id;
      const open = !isUndone(tv.turn) || openUndone.has(id);
      const prev = this.turns.get(id);
      let entry: TurnEntry;
      if (
        prev !== undefined &&
        prev.view === tv &&
        prev.requests === requests &&
        prev.open === open
      ) {
        entry = prev;
      } else {
        entry = { view: tv, requests, open, rows: turnRows(tv, requests, open, prev?.rows) };
      }
      turns.set(id, entry);
      for (const row of entry.rows) rows.push(row);
    }
    this.turns = turns;

    // Requests about no held turn (or outside any turn) still show, last.
    const looseRows = new Map<string, Row>();
    for (const [turnId, list] of requests.byTurn) {
      if (turns.has(turnId)) continue;
      for (const req of list) {
        const row = keep(this.looseRows.get(`req:${req.id}`), requestRow(req));
        looseRows.set(row.key, row);
        rows.push(row);
      }
    }
    this.looseRows = looseRows;

    if (rows.length === 0) rows.push(EMPTY);
    this.last = { view, open: openUndone, rows };
    return rows;
  }
}

const EMPTY: Row = { type: "empty", key: "empty" };

function requestRow(request: Request): Row {
  return { type: "request", key: `req:${request.id}`, request };
}

/** The rows of one turn, keeping the previous row objects whose content is unchanged. */
function turnRows(
  tv: TurnView,
  requests: RequestIndex,
  open: boolean,
  previous: readonly Row[] | undefined,
): Row[] {
  const { turn, items } = tv;
  const undone = isUndone(turn);
  const fresh: Row[] = [];
  const nodes = tree(withSubagentActivity(items, turn), requests.byItem);
  fresh.push({ type: "turn", key: `turn:${turn.id}`, turn, open, count: nodes.length });
  if (open) {
    // Requests about an item this turn does not hold, or about no item, go in place by time.
    const inTurn = new Set<string>(items.map((i) => i.id));
    const loose = (requests.byTurn.get(turn.id) ?? []).slice();
    for (const [itemId, list] of requests.byItem) {
      if (inTurn.has(itemId)) continue;
      for (const r of list) if (r.turn_id === turn.id) loose.push(r);
    }
    loose.sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at));
    let r = 0;
    for (const node of nodes) {
      while (r < loose.length && before(loose[r] as Request, node.item)) {
        fresh.push(requestRow(loose[r++] as Request));
      }
      fresh.push({ type: "item", key: node.item.id, node, undone });
    }
    for (; r < loose.length; r++) fresh.push(requestRow(loose[r] as Request));
  }
  if (endsBadly(turn)) fresh.push({ type: "turn-end", key: `end:${turn.id}`, turn });
  if (previous === undefined) return fresh;
  const byKey = new Map(previous.map((row) => [row.key, row]));
  return fresh.map((row) => keep(byKey.get(row.key), row));
}

function push<V>(map: Map<string, V[]>, key: string, value: V): void {
  const list = map.get(key);
  if (list === undefined) map.set(key, [value]);
  else list.push(value);
}

function before(req: Request, item: AnyItem): boolean {
  return Date.parse(req.created_at) < Date.parse(item.created_at);
}

/**
 * Nests items under their parent (`parent_id`). An item whose parent is not in the list is
 * top-level. A parent cycle cannot hang: each item is placed once.
 */
export function tree(
  items: readonly AnyItem[],
  requests: ReadonlyMap<string, readonly Request[]>,
): ItemNode[] {
  const ids = new Set(items.map((i) => i.id));
  const childrenOf = new Map<string, AnyItem[]>();
  const roots: AnyItem[] = [];
  for (const item of items) {
    const parent = item.parent_id;
    if (parent !== undefined && parent !== null && parent !== item.id && ids.has(parent)) {
      push(childrenOf, parent, item);
    } else {
      roots.push(item);
    }
  }
  const placed = new Set<string>();
  const build = (item: AnyItem): ItemNode => {
    placed.add(item.id);
    const kids = (childrenOf.get(item.id) ?? []).filter((c) => !placed.has(c.id));
    for (const k of kids) placed.add(k.id);
    return { item, children: kids.map(build), requests: requests.get(item.id) ?? NONE };
  };
  const out = roots.map(build);
  // Items caught in a parent cycle have no root; show them at the top level.
  for (const item of items) if (!placed.has(item.id)) out.push(build(item));
  return out;
}

const NONE: readonly Request[] = [];

/** `prev` when it has the same content as `next`, else `next`. */
function keep(prev: Row | undefined, next: Row): Row {
  return prev !== undefined && sameRow(prev, next) ? prev : next;
}

function sameRow(a: Row, b: Row): boolean {
  if (a.type !== b.type) return false;
  const ra = a as unknown as Record<string, unknown>;
  const rb = b as unknown as Record<string, unknown>;
  const keys = Object.keys(rb);
  if (Object.keys(ra).length !== keys.length) return false;
  for (const k of keys) {
    if (k === "node") {
      if (!sameNode(ra[k] as ItemNode, rb[k] as ItemNode)) return false;
    } else if (!Object.is(ra[k], rb[k])) {
      return false;
    }
  }
  return true;
}

/** Same item, same requests, same children (recursively), by identity. */
export function sameNode(a: ItemNode, b: ItemNode): boolean {
  if (a === b) return true;
  if (a.item !== b.item) return false;
  if (!sameList(a.requests, b.requests)) return false;
  if (a.children.length !== b.children.length) return false;
  for (let i = 0; i < a.children.length; i++) {
    if (!sameNode(a.children[i] as ItemNode, b.children[i] as ItemNode)) return false;
  }
  return true;
}

function sameList<T>(a: readonly T[], b: readonly T[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}
