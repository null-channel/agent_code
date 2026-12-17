// Hooks onto the app's services: the client, its connection status, the server feed and
// session stores. Every store is read with `useSyncExternalStore`, so components re-render
// only when the part they read changes identity.

import type {
  AgentClient,
  ConnectionStatus,
  ReadableStore,
  ServerView,
  SessionStore,
  SessionView,
} from "@agentcode/client";
import { emptyView } from "@agentcode/client";
import type { InitializeResult, SessionId } from "@agentcode/protocol";
import { useContext, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { AppContext, type AppServices, ServerViewContext } from "../../app/context";
import type { ConnectionInfo } from "../../extensions/types";
import { sessionFrames } from "./session-frames";

/** The app's services. Throws outside `App`, which is a programming error. */
export function useApp(): AppServices {
  const app = useContext(AppContext);
  if (app === null) throw new Error("useApp must be used inside <App>");
  return app;
}

/** Reads a store; re-renders when its snapshot changes. */
export function useStore<T>(store: ReadableStore<T>): T {
  return useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot);
}

/** The current client, or null when no server is chosen. */
export function useClient(): AgentClient | null {
  return useStore(useApp().connection);
}

const IDLE: ConnectionStatus = { state: "idle" };
const idleStore: ReadableStore<ConnectionStatus> = {
  getSnapshot: () => IDLE,
  subscribe: () => () => {},
};

/** The current client's connection status (`idle` when there is no client). */
export function useConnectionStatus(): ConnectionStatus {
  const client = useClient();
  return useStore(client?.status ?? idleStore);
}

/** The latest `initialize` result per client, kept while it reconnects. */
const lastInit = new WeakMap<AgentClient, InitializeResult>();

/**
 * The connection's client, call function, server identity and scopes. Null until the
 * current client has connected once; it stays set while the client reconnects (calls made
 * meanwhile wait for the connection).
 */
export function useConnectionInfo(): ConnectionInfo | null {
  const client = useClient();
  const status = useConnectionStatus();
  if (client !== null && status.state === "connected") {
    lastInit.set(client, status.handshake.initialize);
  }
  const init = client === null ? undefined : lastInit.get(client);
  return useMemo(() => {
    if (client === null || init === undefined) return null;
    return {
      client,
      call: client.call.bind(client) as AgentClient["call"],
      server: init,
      scopes: init.scopes,
    };
  }, [client, init]);
}

/** The server feed: projects, sessions by project with status, agents. */
export function useServerView(): ServerView {
  return useContext(ServerViewContext);
}

/**
 * Subscribes to a session for as long as the component is mounted, and returns its live
 * view. The subscription moves to a new client when the connection is replaced.
 */
function useSessionStore(sessionId: SessionId): ReadableStore<SessionView> {
  const client = useClient();
  const [store, setStore] = useState<SessionStore | null>(null);
  useEffect(() => {
    if (client === null) {
      setStore(null);
      return;
    }
    const s = client.session(sessionId);
    setStore(s);
    return () => {
      client.releaseSession(sessionId);
    };
  }, [client, sessionId]);
  const fallback = useMemo(() => staticStore(emptyView(sessionId)), [sessionId]);
  return store !== null && store.sessionId === sessionId ? store : fallback;
}

export function useSessionView(sessionId: SessionId): SessionView {
  const active = useSessionStore(sessionId);
  const frames = useMemo(() => sessionFrames(active), [active]);
  return useStore(frames);
}

// The waiting indicator and jump shortcut need no update when only output changes.
export function useOpenRequests(sessionId: SessionId): SessionView["openRequests"] {
  const store = useSessionStore(sessionId);
  const read = () => store.getSnapshot().openRequests;
  return useSyncExternalStore(store.subscribe, read, read);
}

function staticStore<T>(value: T): ReadableStore<T> {
  return { getSnapshot: () => value, subscribe: () => () => {} };
}
