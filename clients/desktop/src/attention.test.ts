import type { SessionSummary } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { AttentionTracker } from "./attention";

function s(id: string, status: string, extra: Partial<SessionSummary> = {}): SessionSummary {
  return {
    id,
    status,
    title: `Session ${id}`,
    archived: false,
    agent_id: "mock",
    project_id: "prj_1",
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    workspace: { mode: "in_place", path: "/p" },
    ...extra,
  } as SessionSummary;
}

describe("attention", () => {
  it("says nothing about what it sees first, then reports changes", () => {
    const t = new AttentionTracker();
    expect(t.update("srv", [s("a", "running"), s("b", "waiting")])).toEqual({
      notes: [],
      waiting: 1,
      running: true,
    });

    const u = t.update("srv", [s("a", "waiting"), s("b", "running")]);
    expect(u.waiting).toBe(1);
    expect(u.notes).toEqual([
      { title: "Waiting for your answer", body: "Session a", serverId: "srv", sessionId: "a" },
    ]);

    const v = t.update("srv", [s("a", "running"), s("b", "idle")]);
    expect(v.notes.map((n) => [n.sessionId, n.title])).toEqual([["b", "Finished a turn"]]);
    expect(v.waiting).toBe(0);

    const w = t.update("srv", [s("a", "error"), s("b", "idle")]);
    expect(w.notes.map((n) => [n.sessionId, n.title])).toEqual([["a", "Stopped with an error"]]);

    // Nothing changed: nothing to say.
    expect(t.update("srv", [s("a", "error"), s("b", "idle")]).notes).toEqual([]);
  });

  it("a new session that already waits is reported; archived ones are not counted", () => {
    const t = new AttentionTracker();
    t.update("srv", []);
    const u = t.update("srv", [
      s("n", "waiting", { title: undefined } as unknown as Partial<SessionSummary>),
      s("x", "waiting", { archived: true }),
    ]);
    expect(u.waiting).toBe(1);
    expect(u.notes).toEqual([
      {
        title: "Waiting for your answer",
        body: "Untitled session",
        serverId: "srv",
        sessionId: "n",
      },
    ]);
  });

  it("stays busy until the last unarchived session stops running", () => {
    const t = new AttentionTracker();
    const archived = s("old", "running", { archived: true });
    expect(t.update("srv", [s("a", "running"), s("b", "running")]).running).toBe(true);
    expect(t.update("srv", [s("a", "idle"), s("b", "running")]).running).toBe(true);
    expect(t.update("srv", [archived, s("b", "waiting")]).running).toBe(false);
  });

  it("starts over on another server", () => {
    const t = new AttentionTracker();
    t.update("one", [s("a", "running")]);
    expect(t.update("two", [s("a", "idle")]).notes).toEqual([]);
    expect(t.update("two", [s("a", "running")]).notes).toEqual([]);
    expect(t.update("two", [s("a", "idle")]).notes).toHaveLength(1);
  });
});
