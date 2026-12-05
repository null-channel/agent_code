// What the request cards remember outside any one component, for as long as the page is
// open: requests this page answered (their cards close at once), requests it showed while
// open (a later resolution elsewhere updates the card in place), cards the person closed,
// and a pending "focus the card" for a session (from the waiting indicator).

import type { Request, RequestId, SessionId } from "@agentcode/protocol";

const answeredHere = new Set<RequestId>();
const seenOpen = new Set<RequestId>();
const closed = new Set<RequestId>();

/** Marks a request as answered from this page, before the call goes out. */
export function markAnswered(id: RequestId): void {
  answeredHere.add(id);
}

/** Undoes `markAnswered` when the call failed. */
export function unmarkAnswered(id: RequestId): void {
  answeredHere.delete(id);
}

export function markSeenOpen(id: RequestId): void {
  seenOpen.add(id);
}

export function markClosed(id: RequestId): void {
  closed.add(id);
}

/**
 * The requests to show as cards: every open one, then those resolved or expired elsewhere
 * that the person saw open here (or that belong to the running turn), until they close them
 * or a later turn starts. A request answered from this page closes at once.
 */
export function visibleRequests(
  requests: readonly Request[],
  runningTurnId: string | null,
  latestTurnId: string | null,
): Request[] {
  return requests.filter((r) => {
    if (r.status === "open") return true;
    if (answeredHere.has(r.id) || closed.has(r.id)) return false;
    if (runningTurnId !== null && r.turn_id === runningTurnId) return true;
    if (!seenOpen.has(r.id)) return false;
    return r.turn_id === undefined || latestTurnId === null || r.turn_id === latestTurnId;
  });
}

// Focus requests: the waiting indicator asks for the first card of a session to be focused;
// the request cards take the request when they render for that session.

let pendingFocus: SessionId | null = null;
const listeners = new Set<() => void>();

/** Asks the request cards of `sessionId` to move the focus to its first open card. */
export function requestCardFocus(sessionId: SessionId): void {
  pendingFocus = sessionId;
  for (const l of listeners) l();
}

/** Takes a pending focus request for `sessionId`, if there is one. */
export function takeCardFocus(sessionId: SessionId): boolean {
  if (pendingFocus !== sessionId) return false;
  pendingFocus = null;
  return true;
}

export function onCardFocusRequest(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

// The prompt of each mounted composer, so that the focus has somewhere to go when the card
// holding it closes (otherwise it falls to the page body and a keyboard user is lost).

const prompts = new Map<SessionId, () => void>();

/** Registers how to focus the prompt of `sessionId`; returns the unregister function. */
export function registerPrompt(sessionId: SessionId, focus: () => void): () => void {
  prompts.set(sessionId, focus);
  return () => {
    if (prompts.get(sessionId) === focus) prompts.delete(sessionId);
  };
}

/** Moves the focus to the prompt of `sessionId`, when its composer is mounted. */
export function focusPrompt(sessionId: SessionId): void {
  prompts.get(sessionId)?.();
}

// Where the keys' cursor was before it went into a request card (`r`, `gr`, `:respond`), to
// go back to when it leaves the card.

let cursorBefore: HTMLElement | null = null;

/** Notes where the cursor is before it goes into a card (not when it is in one already). */
export function rememberCursor(el: Element | null): void {
  if (el instanceof HTMLElement && el.closest("[data-request-id]") === null) cursorBefore = el;
}

/** Where the cursor was before it went into a card, while that is still in the page. */
export function cursorBeforeCard(): HTMLElement | null {
  return cursorBefore?.isConnected === true ? cursorBefore : null;
}

// Whether a session's open cards are on screen, so the waiting indicator stays out of the
// way while the person can already see what is asked.

const cardsInView = new Set<SessionId>();
const viewListeners = new Set<() => void>();

/** Says whether the open cards of `sessionId` are on screen now. */
export function setCardsInView(sessionId: SessionId, inView: boolean): void {
  if (cardsInView.has(sessionId) === inView) return;
  if (inView) cardsInView.add(sessionId);
  else cardsInView.delete(sessionId);
  for (const l of viewListeners) l();
}

export function areCardsInView(sessionId: SessionId): boolean {
  return cardsInView.has(sessionId);
}

export function onCardsInView(listener: () => void): () => void {
  viewListeners.add(listener);
  return () => {
    viewListeners.delete(listener);
  };
}

/** Forgets everything (tests). */
export function resetRequestState(): void {
  answeredHere.clear();
  seenOpen.clear();
  closed.clear();
  cardsInView.clear();
  pendingFocus = null;
  cursorBefore = null;
}
