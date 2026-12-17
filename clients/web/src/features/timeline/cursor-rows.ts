// The conversation's rows as the keys see them (docs/keyboard.md 3.3): the rows the cursor
// can be on, the turn each belongs to, what opens and closes on a row, and what `yy` copies.
// Plain functions over the timeline's row model; the keys themselves are in
// useConversationKeys.ts.

import type { SessionView } from "@agentcode/client";
import { isKnownItem, isKnownToolContent } from "@agentcode/protocol";
import type { ListRow } from "./RowView";
import { type ItemNode, isUndone, type Row } from "./rows";
import type { ToggleStore } from "./state";
import { toolOpenByDefault } from "./ToolCall";

/** A row the cursor can be on. */
export interface CursorRow {
  /** The row's key, which is also its `data-keys-row`. */
  readonly key: string;
  readonly row: Row;
  /** The index (`Turn.index`, from 0) of the turn it belongs to, when that turn is held. */
  readonly turn: number | null;
}

export interface CursorIndex {
  readonly rows: readonly CursorRow[];
  /** Position in `rows` by key. */
  readonly at: ReadonlyMap<string, number>;
  /** Position in `rows` of each turn's header, by `Turn.index`. */
  readonly headers: ReadonlyMap<number, number>;
}

/** Whether the cursor stops on rows of this type: items, turns, request records, endings. */
export function isCursorRow(row: ListRow): row is Row {
  return (
    row.type === "turn" || row.type === "item" || row.type === "request" || row.type === "turn-end"
  );
}

/** The cursor's rows of `list`, with their turns. */
export function cursorIndex(list: readonly ListRow[], view: SessionView): CursorIndex {
  const turnOf = new Map<string, number>();
  for (const tv of view.turns) turnOf.set(tv.turn.id, tv.turn.index);
  const rows: CursorRow[] = [];
  const at = new Map<string, number>();
  const headers = new Map<number, number>();
  for (const row of list) {
    if (!isCursorRow(row)) continue;
    let turn: number | null = null;
    if (row.type === "turn" || row.type === "turn-end") turn = row.turn.index;
    else if (row.type === "item") turn = turnOf.get(row.node.item.turn_id) ?? null;
    else if (row.type === "request") turn = turnOf.get(row.request.turn_id ?? "") ?? null;
    if (row.type === "turn") headers.set(row.turn.index, rows.length);
    at.set(row.key, rows.length);
    rows.push({ key: row.key, row, turn });
  }
  return { rows, at, headers };
}

/** What `Enter`, `za`, `zo` and `zc` open and close on a row. */
export interface Fold {
  readonly open: boolean;
  set(open: boolean): void;
}

export interface FoldState {
  readonly toggles: ToggleStore;
  readonly setUndoneOpen: (turnId: string, open: boolean) => void;
}

/** The fold of an item: a tool call's details or the reasoning. */
function itemFold(node: ItemNode, toggles: ToggleStore): Fold | null {
  const item = node.item;
  if (!isKnownItem(item)) return null;
  let key: string;
  let fallback = false;
  if (item.kind === "tool_call") {
    key = `tool:${item.id}`;
    fallback = toolOpenByDefault(item.tool.kind);
  } else if (item.kind === "reasoning") {
    key = `reasoning:${item.id}`;
  } else {
    return null;
  }
  return { open: toggles.get(key, fallback), set: (open) => toggles.set(key, open) };
}

/** The row's fold: an undone turn's items, a tool call's details, the reasoning. */
export function foldOf(row: Row, state: FoldState): Fold | null {
  if (row.type === "turn") {
    if (!isUndone(row.turn)) return null;
    const id = row.turn.id;
    return { open: row.open, set: (open) => state.setUndoneOpen(id, open) };
  }
  if (row.type === "item") return itemFold(row.node, state.toggles);
  return null;
}

/** Opens or closes every fold of the conversation, nested items too. */
export function setAllFolds(
  index: CursorIndex,
  state: FoldState & { readonly setAllUndone: (open: boolean) => void },
  open: boolean,
): void {
  const visit = (node: ItemNode) => {
    itemFold(node, state.toggles)?.set(open);
    for (const child of node.children) visit(child);
  };
  for (const { row } of index.rows) if (row.type === "item") visit(row.node);
  state.setAllUndone(open);
}

/**
 * What `yy` copies from a row: a message as written, a tool call's command and output, a
 * plan's entries, a notice. Null for rows whose shown text is the thing (the engine's `yy`
 * copies that).
 */
export function copyText(row: Row): string | null {
  if (row.type !== "item") return null;
  const item = row.node.item;
  if (!isKnownItem(item)) return null;
  switch (item.kind) {
    case "user_message":
      return item.content
        .flatMap((b) => (b.type === "text" ? [(b as { text: string }).text] : []))
        .join("\n\n");
    case "agent_message":
    case "reasoning":
      return item.text;
    case "plan":
      return item.entries.map((e) => e.text).join("\n");
    case "notice":
      return item.text;
    case "tool_call": {
      const parts: string[] = [];
      for (const c of item.content) {
        if (!isKnownToolContent(c)) continue;
        if (c.type === "terminal") parts.push(`$ ${c.command}\n${c.output}`);
        else if (c.type === "text") parts.push(c.text);
        else if (c.type === "diff") parts.push(c.unified);
      }
      return parts.length > 0 ? parts.join("\n\n") : (item.tool.title ?? item.tool.name);
    }
    default:
      return null;
  }
}
