// The app-wide services, provided once by `App` and read through the hooks in
// `common/hooks`. Features read them through those hooks, never through this module.

import { emptyServerView, type ServerView } from "@agentcode/client";
import { createContext } from "react";
import type { Registry } from "../extensions/registry";
import type { Connection } from "./connection/connection";
import type { ServerList } from "./connection/servers";
import type { ThemeStore } from "./theme";

export interface AppServices {
  readonly servers: ServerList;
  readonly connection: Connection;
  readonly theme: ThemeStore;
  readonly registry: Registry;
}

export const AppContext = createContext<AppServices | null>(null);

/** The server feed of the current client, shared by the whole frame. */
export const ServerViewContext = createContext<ServerView>(emptyServerView());
