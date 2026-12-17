// The view of one session: an immutable snapshot built by the session reducer.

import type {
  AnyItem,
  Capabilities,
  ItemId,
  MachineId,
  RateLimitInfo,
  Request,
  Session,
  SessionConfig,
  SessionId,
  SessionStatus,
  Turn,
  TurnId,
  Usage,
  WorkspacePushedData,
} from "@agentcode/protocol";
import { isFinalItemStatus } from "@agentcode/protocol";
import { sameElements } from "./share.js";

/** Whether the view is in step with the server. */
export type SyncState =
  /** Nothing applied yet: waiting for a snapshot. */
  | "empty"
  /** In step: events apply as they come. */
  | "synced"
  /** The server sent `sync.lost`; waiting for the resubscribe's result. */
  | "lost"
  /** A durable event arrived out of order; durable events wait for a resubscribe. */
  | { readonly gap: { readonly expected: number; readonly got: number } };

/** The last push of a session's work (`workspace.pushed`), and when it happened. */
export interface LastPush extends WorkspacePushedData {
  /** The event's `ts`. */
  readonly at: string;
}

/** One held turn and its held items in display order. */
export interface TurnView {
  readonly turn: Turn;
  /** Oldest first. The oldest turn may be partial while `hasOlder` is true. */
  readonly items: readonly AnyItem[];
}

/** Items whose turn is not held (older than the window), grouped by turn. */
export interface OrphanGroup {
  readonly turnId: TurnId;
  readonly items: readonly AnyItem[];
}

/**
 * A complete, immutable view of one session. Every part keeps its identity until its
 * content changes, so components can compare by reference.
 */
export interface SessionView {
  readonly sessionId: SessionId;
  readonly sync: SyncState;
  /** The last durable `seq` applied: the `after_seq` for a resubscribe. Null before a snapshot. */
  readonly lastSeq: number | null;
  /** Older turns or items exist on the server; page them with `session/items`. */
  readonly hasOlder: boolean;
  /** The session with every patch applied, `last_seq` set to the cursor. Null before a snapshot. */
  readonly session: Session | null;
  /** Shortcuts into `session`. */
  readonly status: SessionStatus | null;
  readonly usage: Usage | null;
  /** Latest report per window, newest first. Snapshots have no report time. */
  readonly rateLimits: readonly (RateLimitInfo & { readonly reportedAt?: string })[];
  readonly config: SessionConfig | null;
  readonly capabilities: Capabilities | null;
  /** Held turns by `index`, oldest first. Rewound turns stay, with `rewound_at` set. */
  readonly turns: readonly TurnView[];
  /** Items whose turn is not held, grouped by turn id (sorted). */
  readonly orphans: readonly OrphanGroup[];
  /** Every held request, open and resolved, in arrival order. */
  readonly requests: readonly Request[];
  /** The requests still open. */
  readonly openRequests: readonly Request[];
  /** The running turn, if any (the latest one with status `running`). */
  readonly runningTurn: Turn | null;
  /** Set when subscribing failed for good (unknown session, missing scope). */
  readonly error: { readonly code: number; readonly message: string } | null;
  /**
   * Set when subscribing failed with `unavailable`: the session's machine is not connected.
   * `machineId` is the machine the error named (null when it named none). Nothing retries
   * on a timer: the client subscribes again when `machine.changed` says that machine is
   * connected (the server feed must be running, `client.server()`), or after a reconnect.
   * What is held stays as it was. Cleared when a subscribe succeeds.
   */
  readonly unreachable: { readonly machineId: MachineId | null } | null;
  /**
   * The last `workspace.pushed` seen since the view was created, with `error` when that
   * push failed. Kept across a snapshot (which carries no events), so it may be older than
   * the server's last push; ask `workspace/status` for the current state.
   */
  readonly lastPush: LastPush | null;
}

/** An empty view: nothing applied yet. */
export function emptyView(sessionId: SessionId): SessionView {
  return {
    sessionId,
    sync: "empty",
    lastSeq: null,
    hasOlder: false,
    session: null,
    status: null,
    usage: null,
    rateLimits: [],
    config: null,
    capabilities: null,
    turns: [],
    orphans: [],
    requests: [],
    openRequests: [],
    runningTurn: null,
    error: null,
    unreachable: null,
    lastPush: null,
  };
}

/** Recomputes the derived fields of `next`, keeping those of `prev` that did not change. */
export function derive(prev: SessionView, next: SessionView): SessionView {
  const session = next.session;
  const openRequests =
    next.requests === prev.requests
      ? prev.openRequests
      : sameElements(
          prev.openRequests,
          next.requests.filter((r) => r.status === "open"),
        );
  let runningTurn = prev.runningTurn;
  if (next.turns !== prev.turns) {
    runningTurn = null;
    for (let i = next.turns.length - 1; i >= 0; i--) {
      const turn = next.turns[i]?.turn;
      if (turn?.status === "running") {
        runningTurn = turn;
        break;
      }
    }
  }
  return {
    ...next,
    status: session?.status ?? null,
    usage: session?.usage ?? null,
    config: session?.config ?? null,
    capabilities: session?.capabilities ?? null,
    openRequests,
    runningTurn,
  };
}

/** Where an item is held. */
export type ItemLocation =
  | { readonly in: "turn"; readonly group: number; readonly index: number }
  | { readonly in: "orphan"; readonly group: number; readonly index: number };

/** Finds a held item, searching from the newest turn back (in-progress items are recent). */
export function findItem(view: SessionView, id: ItemId): ItemLocation | undefined {
  for (let g = view.turns.length - 1; g >= 0; g--) {
    const items = view.turns[g]?.items ?? [];
    for (let i = items.length - 1; i >= 0; i--) {
      if (items[i]?.id === id) return { in: "turn", group: g, index: i };
    }
  }
  for (let g = 0; g < view.orphans.length; g++) {
    const items = view.orphans[g]?.items ?? [];
    for (let i = 0; i < items.length; i++) {
      if (items[i]?.id === id) return { in: "orphan", group: g, index: i };
    }
  }
  return undefined;
}

/** The item at a location. */
export function itemAt(view: SessionView, loc: ItemLocation): AnyItem | undefined {
  const groups = loc.in === "turn" ? view.turns : view.orphans;
  return groups[loc.group]?.items[loc.index];
}

/** One held item by id. */
export function getItem(view: SessionView, id: ItemId): AnyItem | undefined {
  const loc = findItem(view, id);
  return loc === undefined ? undefined : itemAt(view, loc);
}

/** One held turn by id. */
export function getTurn(view: SessionView, id: TurnId): Turn | undefined {
  return view.turns.find((t) => t.turn.id === id)?.turn;
}

const inProgressCache = new WeakMap<SessionView["turns"], readonly AnyItem[]>();

/** Items still in progress, in display order (an unknown status counts as in progress). */
export function inProgressItems(view: SessionView): readonly AnyItem[] {
  const cached = inProgressCache.get(view.turns);
  if (cached !== undefined && view.orphans.length === 0) return cached;
  const out: AnyItem[] = [];
  for (const t of view.turns) {
    for (const item of t.items) if (!isFinalItemStatus(item.status)) out.push(item);
  }
  for (const g of view.orphans) {
    for (const item of g.items) if (!isFinalItemStatus(item.status)) out.push(item);
  }
  if (view.orphans.length === 0) inProgressCache.set(view.turns, out);
  return out;
}

/** Every held item in display order: by turn, then orphans. */
export function allItems(view: SessionView): AnyItem[] {
  return [...view.turns.flatMap((t) => t.items), ...view.orphans.flatMap((g) => g.items)];
}

/** The oldest held item: the `before_item` cursor for paging back. */
export function oldestItem(view: SessionView): AnyItem | undefined {
  for (const t of view.turns) {
    const first = t.items[0];
    if (first !== undefined) return first;
  }
  return undefined;
}
