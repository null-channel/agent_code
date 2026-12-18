// One lightweight snapshot per connection, including sessions that aren't open.
// CONTRACT: server-local workflow/activity returns counts only, never hook commands.
import type { SessionId } from "@agentcode/protocol";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useReducer,
  useState,
} from "react";
import { useConnectionInfo, useConnectionStatus } from "./hooks/app";
import { Icon } from "./icons/icons";
import { own } from "./lookup";

type Sessions = Record<string, { running: number; queued: number }>;
const empty: Sessions = {};
const Activity = createContext<Sessions>(empty);
type TrackRun = (request: Promise<unknown>, finishSession?: SessionId) => Promise<unknown>;
const Track = createContext<TrackRun>((request) => request);

export function useTrackWorkflow() {
  return useContext(Track);
}

export function WorkflowActivityProvider({ children }: { children: ReactNode }) {
  const info = useConnectionInfo();
  const connected = useConnectionStatus().state === "connected";
  const caps = info?.server.capabilities;
  const connection =
    connected &&
    info?.scopes.includes("admin") &&
    caps &&
    "workflow_activity" in caps &&
    caps.workflow_activity === true
      ? info
      : null;
  const [snapshot, setSnapshot] = useState<{ connection: typeof connection; sessions: Sessions }>();
  const [revision, refresh] = useReducer((n: number) => n + 1, 0);

  // Commit-and-push blocks later requests on this connection until Git finishes.
  // Keep it visible even if the user closes the dialog or switches sessions.
  const [pending, setPending] = useState<{ connection: typeof connection; id: SessionId }[]>([]);
  const track = useCallback<TrackRun>(
    async (request, finishSession) => {
      const run = finishSession && connection ? { connection, id: finishSession } : null;
      if (run) setPending((previous) => [...previous, run]);
      try {
        return await request;
      } finally {
        if (run) setPending((previous) => previous.filter((entry) => entry !== run));
        refresh();
      }
    },
    [connection],
  );

  useEffect(() => {
    void revision;
    if (!connection) return;
    const controller = new AbortController();
    const { signal } = controller;
    let timer: number;
    const poll = async () => {
      if (document.hidden) return;
      let sessions = empty;
      try {
        const result = (await connection.client.callRaw("workflow/activity", {}, { signal })) as {
          sessions: Sessions;
        };
        if (Object.keys(result.sessions).length) sessions = result.sessions;
      } catch {
        // Drop stale activity on failure and retry on the next poll.
      }
      if (signal.aborted) return;
      setSnapshot({ connection, sessions });
      timer = window.setTimeout(poll, 2000);
    };
    void poll();
    document.addEventListener("visibilitychange", refresh);
    return () => {
      controller.abort();
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, [connection, revision]);

  let sessions = snapshot?.connection === connection ? snapshot.sessions : empty;
  for (const run of pending) {
    if (run.connection === connection && !own(sessions, run.id)) {
      sessions = { ...sessions, [run.id]: { running: 1, queued: 0 } };
    }
  }
  return (
    <Track.Provider value={track}>
      <Activity.Provider value={sessions}>{children}</Activity.Provider>
    </Track.Provider>
  );
}

export function WorkflowIndicator({ sessionId }: { sessionId: SessionId }) {
  const activity = own(useContext(Activity), sessionId);
  if (!activity) return null;
  const { running, queued } = activity;
  if (!Number.isSafeInteger(running) || !Number.isSafeInteger(queued) || !(running || queued))
    return null;
  const count = running || queued;
  const label = count === 1 ? "Workflow" : `${count} workflows`;
  return (
    <span className="flex items-center gap-1 text-xs font-medium text-accent">
      <Icon name="refresh" size={13} className={running ? "motion-safe:animate-spin" : undefined} />
      {label} {running ? "running" : "queued"}
      {running > 0 && queued > 0 && ` · ${queued} queued`}
    </span>
  );
}
