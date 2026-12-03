// Hand-made turns, items and requests for timeline tests.

import type { TurnView } from "@agentcode/client";
import type {
  AnyEvent,
  AnyItem,
  Item,
  Request,
  SessionId,
  Turn,
  TurnId,
} from "@agentcode/protocol";

const T0 = Date.parse("2026-01-01T00:00:00.000Z");

/** A timestamp `n` seconds after a fixed start. */
export function ts(n: number): string {
  return new Date(T0 + n * 1000).toISOString();
}

export function turn(sessionId: SessionId, index: number, extra: Partial<Turn> = {}): Turn {
  return {
    id: `trn_${String(index).padStart(4, "0")}` as TurnId,
    index,
    session_id: sessionId,
    started_at: ts(index * 100),
    status: "completed",
    usage: {},
    ...extra,
  };
}

let seq = 0;

/** An item of turn `t`; `body` holds the kind and its fields. */
export function item(t: Turn, body: Record<string, unknown>, extra: Partial<Item> = {}): AnyItem {
  seq += 1;
  return {
    id: `itm_${String(seq).padStart(6, "0")}`,
    turn_id: t.id,
    status: "completed",
    created_at: ts(t.index * 100 + (seq % 90)),
    ...body,
    ...extra,
  } as AnyItem;
}

export function agentText(t: Turn, text: string, extra: Partial<Item> = {}): AnyItem {
  return item(t, { kind: "agent_message", text }, extra);
}

export function userText(t: Turn, text: string): AnyItem {
  return item(t, { kind: "user_message", content: [{ type: "text", text }] });
}

export function toolCall(t: Turn, kind: string, content: unknown[], extra: Partial<Item> = {}) {
  return item(
    t,
    {
      kind: "tool_call",
      tool: { kind, name: "tool", title: `A ${kind} call` },
      content,
      locations: [],
    },
    extra,
  );
}

export function turnView(t: Turn, items: readonly AnyItem[]): TurnView {
  return { turn: t, items };
}

/** An `item.delta` event. */
export function delta(
  sessionId: SessionId,
  itemId: string,
  text: string,
  channel = "text",
): AnyEvent {
  return {
    scope: "session",
    session_id: sessionId,
    ts: ts(0),
    type: "item.delta",
    data: { item_id: itemId, channel, text },
  } as AnyEvent;
}

/** An `item.started` event with a durable `seq`. */
export function started(sessionId: SessionId, it: AnyItem, n: number): AnyEvent {
  return {
    scope: "session",
    session_id: sessionId,
    seq: n,
    ts: ts(0),
    type: "item.started",
    data: { item: it },
  } as AnyEvent;
}

export function permissionRequest(
  sessionId: SessionId,
  t: Turn,
  extra: Partial<Request> & Record<string, unknown> = {},
): Request {
  return {
    id: "req_0001",
    session_id: sessionId,
    turn_id: t.id,
    created_at: ts(t.index * 100 + 1),
    liveness: "live",
    status: "open",
    kind: "permission",
    permission: {
      title: "Run `rm -rf build`",
      options: [
        { id: "allow", kind: "allow_once", label: "Allow once" },
        { id: "deny", kind: "deny", label: "Deny" },
      ],
    },
    ...extra,
  } as Request;
}
