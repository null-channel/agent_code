// A prompt typed before its session existed: the project's page takes the first prompt and
// starts the session, and the session's own prompt box sends it when it appears. Kept here,
// between the two, because a feature and the frame do not import from each other; kept in
// memory only, for as long as the page is open.

const queued = new Map<string, string>();

/** Keeps `text` as the first prompt of session `sessionId`, to be sent when it opens. */
export function queueFirstPrompt(sessionId: string, text: string): void {
  if (text.trim() === "") return;
  queued.set(sessionId, text);
}

/** The first prompt kept for `sessionId`, once: a second call finds nothing. */
export function takeFirstPrompt(sessionId: string): string | null {
  const text = queued.get(sessionId);
  if (text === undefined) return null;
  queued.delete(sessionId);
  return text;
}
