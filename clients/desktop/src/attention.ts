// What deserves the person's attention: a session that starts waiting for an answer, or
// finishes (or fails) a turn. Worked out from the server feed's session statuses, which every
// server sends, so it needs nothing from the agents and never looks at their names.
//
// The shell shows a notification only while the window is not focused, and keeps the tray
// and badge count of waiting sessions.

import type { SessionStatus, SessionSummary } from "@agentcode/protocol";

/** A notification to show (see `Note` in src-tauri/src/notify.rs). */
export interface Note {
  readonly title: string;
  readonly body: string;
  readonly serverId: string;
  readonly sessionId: string;
}

export interface AttentionUpdate {
  readonly notes: readonly Note[];
  /** Sessions waiting for an answer now. */
  readonly waiting: number;
  /** At least one visible session is working. */
  readonly running: boolean;
}

function noteFor(before: SessionStatus, now: SessionStatus): string | null {
  if (now === "waiting" && before !== "waiting") return "Waiting for your answer";
  if (before === "running" && now === "idle") return "Finished a turn";
  if (before === "running" && now === "error") return "Stopped with an error";
  return null;
}

/** Follows session statuses on one server and reports what changed. */
export class AttentionTracker {
  private serverId: string | null = null;
  private readonly last = new Map<string, SessionStatus>();

  /**
   * The sessions of `serverId` as the feed has them now. A session seen for the first time
   * (after connecting, or created meanwhile) gives no note, except when it is already
   * waiting and was not known before on a server already followed.
   */
  update(serverId: string, sessions: readonly SessionSummary[]): AttentionUpdate {
    const first = this.serverId !== serverId;
    if (first) {
      this.serverId = serverId;
      this.last.clear();
    }
    const notes: Note[] = [];
    let waiting = 0;
    let running = false;
    const seen = new Set<string>();
    for (const s of sessions) {
      if (s.archived) continue;
      seen.add(s.id);
      if (s.status === "running") running = true;
      if (s.status === "waiting") waiting += 1;
      const before = this.last.get(s.id);
      this.last.set(s.id, s.status);
      if (first) continue;
      const title =
        before === undefined
          ? s.status === "waiting"
            ? "Waiting for your answer"
            : null
          : noteFor(before, s.status);
      if (title !== null) {
        notes.push({
          title,
          body: s.title ?? "Untitled session",
          serverId,
          sessionId: s.id,
        });
      }
    }
    for (const id of [...this.last.keys()]) if (!seen.has(id)) this.last.delete(id);
    return { notes, waiting, running };
  }

  /** Forgets everything (no server is current). */
  reset(): void {
    this.serverId = null;
    this.last.clear();
  }
}
