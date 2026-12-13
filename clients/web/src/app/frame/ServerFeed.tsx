// Holds the server feed (projects, sessions, agents) of the current client for the whole
// frame, and hands its view to everything below through `useServerView`.

import { emptyServerView, type ServerStore } from "@agentcode/client";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { useApp, useClient, useStore } from "../../common/hooks/app";
import { ServerViewContext } from "../context";

export function ServerFeedProvider({ children }: { readonly children: ReactNode }) {
  const client = useClient();
  const { serverSessions, servers } = useApp();
  const [store, setStore] = useState<ServerStore | null>(null);
  useEffect(() => {
    if (client === null) {
      setStore(null);
      return;
    }
    const feed = client.server();
    const server = servers.current();
    const stop = server && serverSessions.reviews.watch(server.id, feed);
    setStore(feed);
    return () => {
      stop?.();
      client.releaseServer();
    };
  }, [client, serverSessions, servers]);
  const empty = useMemo(() => {
    const v = emptyServerView();
    return { getSnapshot: () => v, subscribe: () => () => {} };
  }, []);
  const view = useStore(store ?? empty);
  return <ServerViewContext.Provider value={view}>{children}</ServerViewContext.Provider>;
}
