// Holds the server feed (projects, sessions, agents) of the current client for the whole
// frame, and hands its view to everything below through `useServerView`.

import { emptyServerView, type ServerStore } from "@agentcode/client";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { useClient, useStore } from "../../common/hooks/app";
import { ServerViewContext } from "../context";

export function ServerFeedProvider({ children }: { readonly children: ReactNode }) {
  const client = useClient();
  const [store, setStore] = useState<ServerStore | null>(null);
  useEffect(() => {
    if (client === null) {
      setStore(null);
      return;
    }
    setStore(client.server());
    return () => client.releaseServer();
  }, [client]);
  const empty = useMemo(() => {
    const v = emptyServerView();
    return { getSnapshot: () => v, subscribe: () => () => {} };
  }, []);
  const view = useStore(store ?? empty);
  return <ServerViewContext.Provider value={view}>{children}</ServerViewContext.Provider>;
}
