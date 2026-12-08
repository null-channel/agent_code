// The app-wide services, provided once by `App` and read through the hooks in
// `common/hooks`. Features read them through those hooks, never through this module.

import { emptyServerView, type ServerView } from "@agentcode/client";
import { createContext } from "react";
import type { HostIntegration } from "../common/host";
import type { Registry } from "../extensions/registry";
import type { KeyEngine } from "../keys/engine";
import type { Connection } from "./connection/connection";
import type { ServerSessions } from "./connection/server-sessions";
import type { ServerList } from "./connection/servers";
import type { LayoutStore } from "./layout";
import type { ThemeStore } from "./theme";

export interface AppServices {
  readonly serverSessions: ServerSessions;
  readonly servers: ServerList;
  readonly connection: Connection;
  readonly theme: ThemeStore;
  /** Where the sidebar is. */
  readonly layout: LayoutStore;
  readonly registry: Registry;
  /** The Vim keys: the engine views reach through `common/hooks/keys`. */
  readonly keys: KeyEngine;
  /** In the desktop app (client kind `desktop`), where a browser's own keys are free. */
  readonly desktop?: boolean;
  /** What the embedding application took over (links, wording); absent in a browser. */
  readonly host?: HostIntegration;
}

export const AppContext = createContext<AppServices | null>(null);

/** The server feed of the current client, shared by the whole frame. */
export const ServerViewContext = createContext<ServerView>(emptyServerView());
