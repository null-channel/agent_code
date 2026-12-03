// What the review pages need to know about a session's turns.

import type { SessionView, TurnView } from "@agentcode/client";
import { type AnyItem, isKnownItem, type Turn, type TurnId } from "@agentcode/protocol";

/** `Turn 3` (indexes start at 0, people count from 1). */
export function turnName(turn: Pick<Turn, "index">): string {
  return `Turn ${turn.index + 1}`;
}

function promptOf(items: readonly AnyItem[]): string {
  for (const item of items) {
    if (!isKnownItem(item) || item.kind !== "user_message") continue;
    for (const block of item.content) {
      if (block.type === "text" && block.text.trim() !== "") return block.text.trim();
    }
  }
  return "";
}

/** The first line of the prompt that started a turn, shortened; empty when not held. */
export function promptSnippet(turn: TurnView, max = 80): string {
  const first = promptOf(turn.items).split("\n")[0] ?? "";
  return first.length > max ? `${first.slice(0, max - 1)}…` : first;
}

/** True when a turn can be the target of a revert: kept in the conversation, with a checkpoint before it. */
export function canRevertTo(turn: Turn): boolean {
  return turn.rewound_at === undefined && turn.checkpoint?.before !== undefined;
}

/** The turns a revert to `turn` undoes: it and every later one not already rewound. */
export function turnsUndoneBy(view: SessionView, turn: Turn): Turn[] {
  return view.turns
    .map((t) => t.turn)
    .filter((t) => t.index >= turn.index && t.rewound_at === undefined);
}

/** `Turn 2` or `turns 2 to 4`, for a list of turns in order. */
export function turnRange(turns: readonly Pick<Turn, "index">[]): string {
  const first = turns[0];
  const last = turns[turns.length - 1];
  if (first === undefined || last === undefined) return "no turns";
  if (first === last) return `turn ${first.index + 1}`;
  return `turns ${first.index + 1} to ${last.index + 1}`;
}

/** Names of turns by id, as far as the view holds them. */
export function namesOf(view: SessionView, ids: readonly TurnId[]): string[] {
  return ids.map((id) => {
    const t = view.turns.find((x) => x.turn.id === id);
    return t !== undefined ? turnName(t.turn) : id;
  });
}

/** A key that changes whenever the session's files may have changed. */
export function changesKey(view: SessionView): string {
  const last = view.turns[view.turns.length - 1]?.turn;
  const rewound = view.turns.filter((t) => t.turn.rewound_at !== undefined).length;
  return `${view.turns.length}:${last?.id ?? ""}:${last?.status ?? ""}:${rewound}`;
}
