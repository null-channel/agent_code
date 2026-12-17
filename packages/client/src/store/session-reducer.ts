// The session reducer: pure functions that turn a subscribe result, then events, deltas
// and pages into a `SessionView` (docs/protocol.md sections 7 and 8). It follows the rules
// of the Rust `ac_client::SessionMirror`, which produced the expected views in fixtures/.
//
// - Durable events apply once, in `seq` order. A repeat is ignored; a gap stops durable
//   events until the next snapshot or replay (sync `gap`).
// - Unknown event types are skipped but still advance the cursor. Items of an unknown kind
//   are kept as they are, so a client can show a neutral placeholder.
// - An item may start in a turn that has already completed.
// - Rewound turns stay, with `rewound_at` set.
// - The oldest turn of a snapshot or page may be partial; older items come in pages.
// - `sync.lost` marks the view `lost` until the resubscribe's result arrives.
//
// Every function returns the same view object when nothing changed.

import type {
  AnyEvent,
  AnyItem,
  Event,
  MachineId,
  Request,
  SessionItemsResult,
  SessionReplay,
  SessionSnapshot,
  SessionSubscribeResult,
} from "@agentcode/protocol";
import {
  applyItemDelta,
  applyItemPatch,
  applySessionPatch,
  isFinalItemStatus,
  isKnownEvent,
  isKnownItem,
} from "@agentcode/protocol";
import {
  insertInFlight,
  setCursor,
  setItemsOfTurn,
  updateItem,
  updateTurn,
  upsertItem,
  upsertRequest,
  upsertTurn,
} from "./session-ops.js";
import { derive, emptyView, findItem, getItem, type SessionView } from "./session-view.js";
import { share } from "./share.js";

/** What applying one update did. */
export type Applied =
  /** The view changed (or may have). */
  | "changed"
  /** Nothing to change: a delta for an item not held or already final, for example. */
  | "unchanged"
  /** A durable event already applied; ignored. */
  | "duplicate"
  /** An event of a type this version does not know, or a malformed one: skipped, cursor advanced. */
  | "skipped"
  /** The view needs a resubscribe (`sync.lost`, a gap, or a result it cannot use). */
  | "needs_resync"
  /** No snapshot yet: the update cannot apply. */
  | "not_synced"
  /** The event is for another session or the server feed. */
  | "wrong_session";

/** The new view and what happened. */
export interface Step {
  readonly view: SessionView;
  readonly applied: Applied;
}

function step(prev: SessionView, next: SessionView, applied: Applied): Step {
  return { view: next === prev ? prev : derive(prev, next), applied };
}

/** Applies a `session/subscribe` result (snapshot or replay). */
export function applySubscribeResult(view: SessionView, result: SessionSubscribeResult): Step {
  const mode = (result as { mode?: unknown }).mode;
  if (mode === "snapshot") return applySnapshot(view, result as SessionSnapshot);
  if (mode === "replay") return applyReplay(view, result as SessionReplay);
  return { view, applied: "needs_resync" };
}

/** Replaces everything with a snapshot, sharing whatever did not change. */
export function applySnapshot(view: SessionView, s: SessionSnapshot): Step {
  let next: SessionView = {
    ...emptyView(view.sessionId),
    session: { ...s.session, last_seq: s.last_seq },
    rateLimits: s.session.rate_limit ? [s.session.rate_limit] : [],
    lastPush: view.lastPush,
  };
  for (const turn of s.turns) next = upsertTurn(next, turn);
  for (const item of s.items) next = upsertItem(next, item);
  for (const item of s.in_flight) next = insertInFlight(next, item);
  next = {
    ...next,
    requests: s.requests,
    lastSeq: s.last_seq,
    hasOlder: s.has_older,
    sync: "synced",
  };
  const shared = share(view, derive(view, next));
  return { view: shared, applied: "changed" };
}

/** Applies a replay: the missed durable events, then the in-progress items, which replace held copies. */
export function applyReplay(view: SessionView, r: SessionReplay): Step {
  if (view.lastSeq === null) return { view, applied: "not_synced" };
  let next: SessionView = view.sync === "lost" ? { ...view, sync: "synced" } : view;
  if (next.unreachable !== null) next = { ...next, unreachable: null };
  for (const ev of r.events) {
    const s = applyEvent(next, ev);
    next = s.view;
    if (s.applied === "needs_resync") return step(view, next, "needs_resync");
  }
  for (const item of r.in_flight) next = insertInFlight(next, item);
  // Never backwards: a replay that ends before the cursor has nothing the view lacks.
  if (next.lastSeq === null || r.last_seq > next.lastSeq) next = setCursor(next, r.last_seq);
  if (next.sync !== "synced") next = { ...next, sync: "synced" };
  return step(view, share(view, derive(view, next)), "changed");
}

/** Checks a durable event's `seq` against the cursor; returns a step when it must not apply. */
function checkSeq(view: SessionView, seq: number): Step | undefined {
  const cursor = view.lastSeq;
  if (cursor === null) return { view, applied: "not_synced" };
  if (seq <= cursor) return { view, applied: "duplicate" };
  if (seq > cursor + 1) {
    return {
      view: { ...view, sync: { gap: { expected: cursor + 1, got: seq } } },
      applied: "needs_resync",
    };
  }
  return undefined;
}

/** Applies one `event` notification's params. Events of other sessions are ignored. */
export function applyEvent(view: SessionView, ev: AnyEvent): Step {
  if (ev.session_id !== view.sessionId) return { view, applied: "wrong_session" };
  const seq = typeof ev.seq === "number" ? ev.seq : undefined;
  if (seq !== undefined) {
    const early = checkSeq(view, seq);
    if (early !== undefined) return early;
  } else if (view.lastSeq === null) {
    return { view, applied: "not_synced" };
  }
  let next: SessionView;
  let applied: Applied;
  try {
    [next, applied] = isKnownEvent(ev) ? applyPayload(view, ev) : [view, "skipped"];
  } catch {
    // Malformed data of a known type: skip it like an unparseable event, still advancing.
    [next, applied] = [view, "skipped"];
  }
  if (seq !== undefined) next = setCursor(next, seq);
  return step(view, next, applied);
}

/** Advances the cursor past an event that could not be read at all (only its `seq` is known). */
export function skipEvent(view: SessionView, seq: number | undefined): Step {
  if (seq === undefined) return { view, applied: "skipped" };
  const early = checkSeq(view, seq);
  if (early !== undefined) return early;
  return step(view, setCursor(view, seq), "skipped");
}

function changed(prev: SessionView, next: SessionView): [SessionView, Applied] {
  return [next, next === prev ? "unchanged" : "changed"];
}

/** Runs `f` on a held item still in progress, of a kind this version knows. */
function withOpenItem(
  view: SessionView,
  id: AnyItem["id"],
  f: (item: Extract<AnyItem, { kind: string }>) => AnyItem | undefined,
): [SessionView, Applied] {
  const loc = findItem(view, id);
  if (loc === undefined) return [view, "unchanged"];
  return changed(
    view,
    updateItem(view, loc, (item) =>
      isFinalItemStatus(item.status) || !isKnownItem(item) ? undefined : f(item),
    ),
  );
}

function applyPayload(view: SessionView, ev: Event): [SessionView, Applied] {
  switch (ev.type) {
    case "session.updated": {
      if (view.session === null) return [view, "unchanged"];
      const session = share(view.session, applySessionPatch(view.session, ev.data));
      return changed(view, session === view.session ? view : { ...view, session });
    }
    case "turn.started":
    case "turn.completed":
      return changed(view, upsertTurn(view, ev.data.turn));
    case "turns.rewound": {
      let next = view;
      for (const id of ev.data.turn_ids) {
        next = updateTurn(next, id, (t) => ({ ...t, rewound_at: ev.data.rewound_at }));
      }
      return changed(view, next);
    }
    case "item.started": {
      const held = getItem(view, ev.data.item.id);
      if (held !== undefined && isFinalItemStatus(held.status)) return [view, "unchanged"];
      return changed(view, upsertItem(view, ev.data.item));
    }
    case "item.completed":
      return changed(view, upsertItem(view, ev.data.item));
    case "item.delta": {
      const { channel, text } = ev.data;
      return withOpenItem(view, ev.data.item_id, (item) =>
        isKnownItem(item) ? applyItemDelta(item, channel, text) : undefined,
      );
    }
    case "item.updated": {
      const { patch } = ev.data;
      return withOpenItem(view, ev.data.item_id, (item) =>
        isKnownItem(item) ? applyItemPatch(item, patch) : undefined,
      );
    }
    case "request.opened":
    case "request.resolved":
      return changed(view, upsertRequest(view, ev.data.request));
    case "usage.updated": {
      const { usage } = ev.data;
      return changed(
        view,
        updateTurn(view, ev.data.turn_id, (t) => ({ ...t, usage })),
      );
    }
    case "rate_limit.updated": {
      if (view.session === null) return [view, "unchanged"];
      const { info } = ev.data;
      const session = share(view.session, { ...view.session, rate_limit: info });
      // Keep the wire field intact for single-limit readers. Bound driver-provided
      // names just as the server does, including when talking to older servers.
      const rateLimits = share(view.rateLimits, [
        { ...info, reportedAt: ev.ts },
        ...view.rateLimits.filter((old) => old.limit !== info.limit).slice(0, 15),
      ]);
      return changed(
        view,
        session === view.session && rateLimits === view.rateLimits
          ? view
          : { ...view, session, rateLimits },
      );
    }
    case "checkpoint.created": {
      const { position, checkpoint } = ev.data;
      if (position !== "before" && position !== "after") return [view, "unchanged"];
      return changed(
        view,
        updateTurn(view, ev.data.turn_id, (t) => ({
          ...t,
          checkpoint: { ...t.checkpoint, [position]: checkpoint },
        })),
      );
    }
    case "workspace.pushed": {
      const lastPush = share(view.lastPush, { ...ev.data, at: ev.ts });
      return changed(view, lastPush === view.lastPush ? view : { ...view, lastPush });
    }
    case "sync.lost":
      return [{ ...view, sync: "lost" }, "needs_resync"];
    case "session.created":
    case "session.changed":
    case "session.deleted":
    case "agent.changed":
    case "project.changed":
      return [view, "wrong_session"];
    default:
      return [view, "skipped"];
  }
}

/**
 * Applies a `session/items` page: older turns, items and requests go before what is held.
 * What is already held wins: it is newer.
 */
export function applyPage(view: SessionView, page: SessionItemsResult): Step {
  let next = view;
  for (const turn of page.turns) {
    if (!next.turns.some((t) => t.turn.id === turn.id)) next = upsertTurn(next, turn);
  }
  const older = new Map<string, AnyItem[]>();
  for (const item of page.items) {
    if (findItem(next, item.id) !== undefined) continue;
    const list = older.get(item.turn_id) ?? [];
    list.push(item);
    older.set(item.turn_id, list);
  }
  for (const [turnId, items] of older) {
    const id = turnId as AnyItem["turn_id"];
    const held =
      next.turns.find((t) => t.turn.id === id)?.items ??
      next.orphans.find((g) => g.turnId === id)?.items ??
      [];
    next = setItemsOfTurn(next, id, [...items, ...held]);
  }
  const fresh = page.requests.filter((r) => !next.requests.some((h) => h.id === r.id));
  if (fresh.length > 0) next = { ...next, requests: [...fresh, ...next.requests] };
  if (next.hasOlder !== page.has_older) next = { ...next, hasOlder: page.has_older };
  return step(view, next, "changed");
}

/**
 * Applies the reply of a call that carries state the events also carry. Only replies that
 * can never move the view backwards are used: a `request/respond` reply resolves a held
 * request that is still open. Whether the reply comes before or after the events it
 * caused, the view ends the same.
 */
export function applyReply(view: SessionView, method: string, result: unknown): Step {
  if (method !== "request/respond" || result === null || typeof result !== "object") {
    return { view, applied: "unchanged" };
  }
  const request = (result as { request?: Request }).request;
  if (request === undefined || request.session_id !== view.sessionId) {
    return { view, applied: "unchanged" };
  }
  const held = view.requests.find((r) => r.id === request.id);
  if (held === undefined || held.status !== "open" || request.status === "open") {
    return { view, applied: "unchanged" };
  }
  const next = upsertRequest(view, request);
  return step(view, next, next === view ? "unchanged" : "changed");
}

/**
 * Records that the session's machine is not connected (`unavailable`, with the machine's
 * id or null), or, with undefined, that it can be reached again.
 */
export function applyUnreachable(view: SessionView, machineId: MachineId | null | undefined): Step {
  const unreachable = machineId === undefined ? null : { machineId };
  const next = share(view, { ...view, unreachable });
  return step(view, next, next === view ? "unchanged" : "changed");
}

/** Records that subscribing failed for good. */
export function applyError(view: SessionView, code: number, message: string): Step {
  const next = { ...view, error: { code, message } };
  return step(view, share(view, next), "changed");
}
