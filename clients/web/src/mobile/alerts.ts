import type { AgentClient, ServerStore } from "@agentcode/client";
import type { SessionId, SessionSummary } from "@agentcode/protocol";

type Alert = { kind: "done" | "input" | "error" | "clear"; id: SessionId; title?: string };

/**
 * Listen to the merged feed directly. React may batch an entire short turn into
 * one render, and the chat being displayed may be on a different machine.
 */
export function watchAgents(
  client: AgentClient,
  server: ServerStore,
  send: (alert: Alert) => void,
) {
  let previous: Map<SessionId, SessionSummary> | undefined;
  const pending = new Map<SessionId, () => void>();
  const posted = new Set<SessionId>();

  function notify(session: SessionSummary, kind: "done" | "input" | "error") {
    posted.add(session.id);
    send({ kind, id: session.id, title: session.title?.trim().slice(0, 100) || "Untitled chat" });
  }

  function clear(id: SessionId) {
    pending.get(id)?.();
    if (posted.delete(id)) send({ kind: "clear", id });
  }

  // Successful, failed and interrupted turns can all return to idle. Borrow
  // the open chat's subscription or fetch just the latest turn, then release it.
  function checkResult(id: SessionId, since: string) {
    const store = client.session(id, { turns: 1, max_bytes: 256 * 1024 });
    const off = store.subscribe(check);
    const timeout = setTimeout(stop, 30_000);
    pending.set(id, stop);
    function stop() {
      clearTimeout(timeout);
      off();
      pending.delete(id);
      client.releaseSession(id);
    }
    function check() {
      const view = store.getSnapshot();
      if (view.error) return stop();
      if (view.sync !== "synced" || view.status !== "idle") return;
      const turn = view.turns.at(-1)?.turn;
      // A request can also be resolved outside a turn. Never announce an
      // older result, including a stale chat snapshot during reconnection.
      if (!turn?.completed_at || Date.parse(turn.completed_at) < Date.parse(since)) return;
      stop();
      const session = server.session(id);
      if (session?.status !== "idle" || turn.rewound_at) return;
      if (turn.status === "completed") notify(session, "done");
      if (turn.status === "failed") notify(session, "error");
    }
    check();
  }

  function update() {
    const view = server.getSnapshot();
    if (view.sync !== "synced") return;
    const archived = new Set(view.projects.filter((p) => p.archived).map((p) => p.id));
    const next = new Map<SessionId, SessionSummary>();
    for (const session of view.sessions) {
      const { id, status } = session;
      if (session.archived || archived.has(session.project_id)) continue;
      next.set(id, session);
      const before = previous?.get(id);
      // Initial lists and machines appearing with historical chats are quiet.
      if (!before || status === before.status) continue;
      clear(id);
      if (status === "waiting") notify(session, "input");
      else if (status === "error") notify(session, "error");
      else if (status === "idle" && (before.status === "running" || before.status === "waiting")) {
        checkResult(id, before.updated_at);
      }
    }
    if (previous) {
      for (const id of previous.keys()) if (!next.has(id)) clear(id);
    }
    previous = next;
  }

  const unsubscribe = server.subscribe(update);
  update();
  return () => {
    unsubscribe();
    for (const stop of pending.values()) stop();
  };
}
