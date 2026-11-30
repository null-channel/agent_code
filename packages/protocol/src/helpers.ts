// Hand-written helpers that mirror the client-side Rust helpers in crates/ac-protocol
// (`Item::apply_patch`, `Item::apply_delta`, `Session::apply_patch`, `ItemStatus::is_final`)
// plus type guards for open unions. Unlike ./generated, this file is edited by hand.
//
// Every helper returns a new object and never mutates its input, so the results can go
// straight into React state.

import { OPEN_UNIONS, type OpenUnionName } from "./generated/constants.js";
import type {
  ContentBlock,
  DeltaChannel,
  Event,
  EventScope,
  Item,
  ItemPatch,
  ItemStatus,
  Request,
  Resolution,
  Session,
  SessionId,
  SessionPatch,
  Timestamp,
  ToolContent,
} from "./generated/types.js";

/**
 * A value of an open union whose tag this version does not know: the tag is a string and
 * every other field is unknown. Render it as a neutral placeholder; never fail on it.
 */
export type UnknownVariant<K extends string> = { readonly [P in K]: string } & {
  readonly [key: string]: unknown;
};

/** An event whose `type` this version does not know. The envelope is still typed. */
export interface UnknownEvent {
  scope: EventScope;
  session_id?: SessionId;
  seq?: number;
  ts: Timestamp;
  type: string;
  data?: unknown;
}

/** An event as received: a known event, or one with an unknown `type`. */
export type AnyEvent = Event | UnknownEvent;

/** The common fields every item has; this set is closed for protocol version 1. */
export type ItemCommon = Pick<
  Item,
  "id" | "turn_id" | "parent_id" | "status" | "created_at" | "completed_at"
>;

/** An item whose `kind` this version does not know. Its common fields are still typed. */
export type UnknownItem = ItemCommon & UnknownVariant<"kind">;

/** An item as received: a known kind, or an unknown one. */
export type AnyItem = Item | UnknownItem;

/**
 * True when `value`'s tag is one this version knows for the named open union (see
 * `OPEN_UNIONS`). The typed guards below are built on it.
 */
export function isKnownTag(union: OpenUnionName, value: object): boolean {
  const { tag, known } = OPEN_UNIONS[union];
  const actual: unknown = (value as Record<string, unknown>)[tag];
  return typeof actual === "string" && (known as readonly string[]).includes(actual);
}

/**
 * Type guards for open unions. The generated union types list only the known variants, but a
 * newer server may send others. Widen the value to its `Any…` type first, then narrow:
 *
 * ```ts
 * const event: AnyEvent = params; // from the `event` notification
 * if (!isKnownEvent(event)) return advanceCursor(event.seq); // event: UnknownEvent
 * switch (event.type) { ... }                                 // event: Event
 * ```
 */
export function isKnownEvent(event: AnyEvent): event is Event {
  return isKnownTag("EventPayload", event);
}

/** Type guard for items. See `isKnownEvent` for the pattern. */
export function isKnownItem(item: AnyItem): item is Item {
  return isKnownTag("ItemBody", item);
}

/** Type guard for user content blocks. */
export function isKnownContentBlock(
  block: ContentBlock | UnknownVariant<"type">,
): block is ContentBlock {
  return isKnownTag("ContentBlock", block);
}

/** Type guard for tool content blocks. */
export function isKnownToolContent(
  block: ToolContent | UnknownVariant<"type">,
): block is ToolContent {
  return isKnownTag("ToolContent", block);
}

/** Type guard for requests (by `kind`). */
export function isKnownRequest(
  request: Request | (Omit<Request, "kind"> & UnknownVariant<"kind">),
): request is Request {
  return isKnownTag("RequestBody", request);
}

/** Type guard for request resolutions (by `type`). */
export function isKnownResolution(
  resolution: Resolution | UnknownVariant<"type">,
): resolution is Resolution {
  return isKnownTag("Resolution", resolution);
}

/**
 * True for `completed`, `failed` and `cancelled`. False for `in_progress` and for a status
 * this version does not know (an unknown status is not final).
 */
export function isFinalItemStatus(status: ItemStatus): boolean {
  return status === "completed" || status === "failed" || status === "cancelled";
}

/** The common fields of an item, without its kind-specific body. */
function commonFields(item: Item, status: ItemStatus): ItemCommon {
  const common: ItemCommon = {
    id: item.id,
    turn_id: item.turn_id,
    status,
    created_at: item.created_at,
  };
  if (item.parent_id !== undefined) common.parent_id = item.parent_id;
  if (item.completed_at !== undefined) common.completed_at = item.completed_at;
  return common;
}

/**
 * Applies an `item.updated` patch: a present `status` replaces the status, and a present
 * `body` replaces every kind-specific field at once (the server always sends the complete
 * body, including text accumulated from deltas). Returns the new item, or `undefined`, when
 * the body's `kind` differs from the item's. Mirrors Rust `Item::apply_patch`.
 */
export function applyItemPatch(item: Item, patch: ItemPatch): Item | undefined {
  const status = patch.status ?? item.status;
  if (patch.body === undefined) {
    return { ...item, status };
  }
  if (patch.body.kind !== item.kind) {
    return undefined;
  }
  // Common fields and body are disjoint by protocol rule, so the spread is the item.
  return { ...commonFields(item, status), ...patch.body } as Item;
}

/**
 * Applies an `item.delta`: appends `text` to `text` of an agent message or reasoning item
 * (channel `text`), or to `output` of the last terminal block of a tool call (channel
 * `output`). Returns the new item, or `undefined` when the item has no such field (wrong
 * kind, no terminal block) or the channel is unknown. Mirrors Rust `Item::apply_delta`.
 */
export function applyItemDelta(item: Item, channel: DeltaChannel, text: string): Item | undefined {
  if (channel === "text" && (item.kind === "agent_message" || item.kind === "reasoning")) {
    return { ...item, text: item.text + text };
  }
  if (channel === "output" && item.kind === "tool_call") {
    const index = item.content.findLastIndex((c) => c.type === "terminal");
    const block = item.content[index];
    if (block === undefined || block.type !== "terminal") {
      return undefined;
    }
    const content = item.content.slice();
    content[index] = { ...block, output: block.output + text };
    return { ...item, content };
  }
  return undefined;
}

/** Every member of `SessionPatch`; `satisfies` makes the compiler flag a missing one. */
const SESSION_PATCH_KEYS = {
  archived: true,
  capabilities: true,
  config: true,
  error: true,
  status: true,
  title: true,
  updated_at: true,
  usage: true,
  workspace: true,
} as const satisfies Record<keyof SessionPatch, true>;

/**
 * Applies a `session.updated` patch: each present member replaces the session's value; absent
 * and `null` members leave it unchanged, and members this version does not know are ignored.
 * A new status other than `error` drops `error`. Mirrors Rust `Session::apply_patch`.
 */
export function applySessionPatch(session: Session, patch: SessionPatch): Session {
  const next: Session = { ...session };
  const present = (value: unknown): boolean => value !== undefined && value !== null;
  if (present(patch.status) && patch.status !== "error") {
    delete next.error;
  }
  const target = next as unknown as Record<string, unknown>;
  for (const [key, value] of Object.entries(patch)) {
    if (Object.hasOwn(SESSION_PATCH_KEYS, key) && present(value)) {
      target[key] = value;
    }
  }
  return next;
}
