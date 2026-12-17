// A prompt typed before its session existed: the project's page takes the first prompt and
// starts the session, and the session's own prompt box sends it when it appears. Kept here,
// between the two, because a feature and the frame do not import from each other; kept in
// memory only, for as long as the page is open.

import { type Draft, isEmptyDraft } from "./prompt/draft";

const queued = new Map<string, Draft>();

/** Keeps `draft` as the first prompt of session `sessionId`, to be sent when it opens. */
export function queueFirstPrompt(sessionId: string, draft: Draft): void {
  if (isEmptyDraft(draft)) return;
  queued.set(sessionId, draft);
}

/** For the loading view while the new session is subscribing. */
export function peekFirstPrompt(sessionId: string): Draft | undefined {
  return queued.get(sessionId);
}

/** The first prompt kept for `sessionId`, once: a second call finds nothing. */
export function takeFirstPrompt(sessionId: string): Draft | null {
  const draft = queued.get(sessionId);
  if (draft === undefined) return null;
  queued.delete(sessionId);
  return draft;
}
