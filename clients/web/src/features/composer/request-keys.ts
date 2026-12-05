// The request keys (docs/keyboard.md 3.4 and section 4): the Neovim plugin's letters, bound
// only while an open request offers that kind of answer, and answering by the option's kind,
// never by its label. The guard: an answer key acts only on a request that has been on
// screen for at least half a second, and only while the window has the focus, so a request
// that appears as a key is pressed is not answered by that key.

import type { Request, RequestId } from "@agentcode/protocol";
import { isKnownRequest } from "@agentcode/protocol";
import { defineKeys } from "../../common/hooks/keys";

export const REQUEST_KEYS = defineKeys({
  section: "Requests",
  keys: {
    a: "Allow once",
    s: "Allow for the session",
    A: "Always allow",
    d: "Deny",
    D: "Always deny",
    r: "Into the request: move over its parts, choose, type an answer or a note",
    x: "Dismiss the request",
  },
  commands: {
    respond: "Into the open request",
  },
});

export const CARD_KEYS = defineKeys({
  section: "In a request",
  keys: {
    j: "The next part or option",
    k: "The previous part or option",
    "<CR>": "Choose the option",
    i: "Type an answer, or a note for the agent",
    "<Esc>": "Leave the request",
  },
});

/** The option kind each answer key chooses. */
export const ANSWER_KINDS = {
  a: "allow_once",
  s: "allow_session",
  A: "allow_always",
  d: "deny",
  D: "deny_always",
} as const;

export type AnswerKey = keyof typeof ANSWER_KINDS;

/** How long a request must have been on screen before a key answers it, in ms. */
export const ANSWER_GUARD_MS = 500;

/** What a card can be asked to do from the keys. */
export interface CardActions {
  /** Chooses the request's first option of this kind; false when it offers none. */
  choose(kind: string): boolean;
  /** Dismisses (declines) the request, with the note if one was typed. */
  dismiss(): void;
  /** Puts the cursor in the card, on its first option. */
  enter(): void;
}

/** The option kinds an open permission request offers. */
export function offeredKinds(request: Request): readonly string[] {
  if (request.status !== "open" || !isKnownRequest(request) || request.kind !== "permission") {
    return [];
  }
  const options = Array.isArray(request.permission.options) ? request.permission.options : [];
  return options.map((o) => o.kind);
}

/** The open requests, the one that has waited longest first. */
export function byAge(requests: readonly Request[]): Request[] {
  return requests
    .filter((r) => r.status === "open")
    .slice()
    .sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at));
}

/**
 * The request under the cursor: the card holding the focus, or an open request's place in
 * the conversation's row under the cursor. Null when the cursor is on neither.
 */
export function requestUnderCursor(
  target: HTMLElement | null,
  row: HTMLElement | null,
): RequestId | null {
  const card = target?.closest<HTMLElement>("[data-request-id]");
  if (card?.dataset.requestId !== undefined) return card.dataset.requestId as RequestId;
  const slots = row?.querySelectorAll<HTMLElement>("[data-request-slot]") ?? [];
  // A row about one open request; with several, none of them is "the" one.
  if (slots.length === 1) return (slots[0]?.dataset.requestSlot ?? null) as RequestId | null;
  return null;
}

/** When each request was first seen on screen here, for the guard. */
export class ShownClock {
  private readonly since = new Map<RequestId, number>();

  /** Notes the requests on screen now (those already noted keep their time). */
  seen(ids: readonly RequestId[], now: number): void {
    for (const id of ids) if (!this.since.has(id)) this.since.set(id, now);
  }

  /** Forgets them all: the cards left the screen. */
  clear(): void {
    this.since.clear();
  }

  /** Whether `id` has been on screen for the guard's time. */
  settled(id: RequestId, now: number): boolean {
    const at = this.since.get(id);
    return at !== undefined && now - at >= ANSWER_GUARD_MS;
  }
}
