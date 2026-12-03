// Small pure helpers on driver items: apply a delta or a driver patch to the body a driver last
// sent, so the session helper can complete an item with everything it accumulated.

import type {
  DeltaChannel,
  DriverItem,
  ItemPatch,
  ItemStatus,
  ToolContent,
} from "@agentcode/protocol";

/** True for `completed`, `failed` and `cancelled`. */
export function isFinalStatus(status: ItemStatus): boolean {
  return status === "completed" || status === "failed" || status === "cancelled";
}

/** True when a delta on `channel` fits the item (text for messages, output for a terminal). */
export function deltaFits(item: DriverItem, channel: DeltaChannel): boolean {
  if (channel === "text") return item.kind === "agent_message" || item.kind === "reasoning";
  if (channel === "output") {
    return item.kind === "tool_call" && item.content.some((c) => c.type === "terminal");
  }
  return false;
}

/** Appends a delta. Returns the item unchanged when the delta does not fit. */
export function applyDelta(item: DriverItem, channel: DeltaChannel, text: string): DriverItem {
  if (channel === "text" && (item.kind === "agent_message" || item.kind === "reasoning")) {
    return { ...item, text: item.text + text };
  }
  if (channel === "output" && item.kind === "tool_call") {
    const index = item.content.findLastIndex((c) => c.type === "terminal");
    const block = item.content[index];
    if (block === undefined || block.type !== "terminal") return item;
    const content = item.content.slice();
    content[index] = { ...block, output: block.output + text };
    return { ...item, content };
  }
  return item;
}

/** The common fields of a driver item. */
function common(
  item: DriverItem,
  status: ItemStatus,
): Pick<DriverItem, "id" | "parent_id" | "status"> {
  const out: Pick<DriverItem, "id" | "parent_id" | "status"> = { id: item.id, status };
  if (item.parent_id !== undefined) out.parent_id = item.parent_id;
  return out;
}

/**
 * Applies a driver `item_updated` patch the way the server merges it (`Item::merge_driver_patch`):
 * the body replaces every field, except that an empty message `text` keeps the accumulated text
 * and an empty terminal `output` keeps the accumulated output when the terminal blocks match by
 * command in order. Returns `undefined` when the body's kind differs from the item's.
 */
export function applyDriverPatch(item: DriverItem, patch: ItemPatch): DriverItem | undefined {
  const status = patch.status ?? item.status;
  const body = patch.body;
  if (body === undefined) return { ...item, status };
  if (body.kind !== item.kind) return undefined;
  if (
    (body.kind === "agent_message" || body.kind === "reasoning") &&
    (item.kind === "agent_message" || item.kind === "reasoning") &&
    body.text === ""
  ) {
    return { ...common(item, status), ...body, text: item.text } as DriverItem;
  }
  if (body.kind === "tool_call" && item.kind === "tool_call") {
    return { ...common(item, status), ...body, content: keepOutput(item.content, body.content) };
  }
  return { ...common(item, status), ...body } as DriverItem;
}

function keepOutput(current: ToolContent[], next: ToolContent[]): ToolContent[] {
  const cur = current.filter((c) => c.type === "terminal");
  const nxt = next.filter((c) => c.type === "terminal");
  if (cur.length !== nxt.length || cur.some((c, i) => c.command !== nxt[i]?.command)) return next;
  let n = 0;
  return next.map((block) => {
    if (block.type !== "terminal") return block;
    const prev = cur[n++];
    return block.output === "" && prev !== undefined ? { ...block, output: prev.output } : block;
  });
}

/** The item with a new status. */
export function withStatus(item: DriverItem, status: ItemStatus): DriverItem {
  return { ...item, status };
}
