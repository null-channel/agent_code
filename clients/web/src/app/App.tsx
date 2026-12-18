// The app: services, the server feed, the trust dialog and the frame.

import type { Backoff } from "@agentcode/client";
import type { ClientInfo } from "@agentcode/protocol";
import { StrictMode } from "react";
import { type ExternalLink, HostContext, type HostWording } from "../common/host";
import { TrustProvider } from "../common/trust/context";
import { WorkflowActivityProvider } from "../common/WorkflowActivity";
import { loadRegistry, type Registry } from "../extensions/registry";
import { KEYBOARD_SETTINGS, KeyEngine, KeysRoot } from "../keys";
import { Connection, type ConnectorFor } from "./connection/connection";
import { ServerSessions } from "./connection/server-sessions";
import { type HostAddresses, pageServer, type SavedServer, ServerList } from "./connection/servers";
import { AppContext, type AppServices } from "./context";
import { Frame } from "./frame/Frame";
import { ServerFeedProvider } from "./frame/ServerFeed";
import { LayoutStore } from "./layout";
import { ThemeStore } from "./theme";

/** Everything the app can be given; all optional. */
export interface AppOptions {
  /**
   * Where servers, tokens, the theme and the keyboard switches are kept. Default
   * `window.localStorage`.
   */
  readonly storage?: Storage | null;
  /**
   * The server that served the page, offered first. Default: the page's own origin when
   * it was served over HTTP(S); pass null to offer none (the desktop shell does).
   */
  readonly pageServer?: { url: string; name: string } | null;
  /**
   * Servers to add to the list unless one with the same URL is already known (for the
   * desktop shell). A known server keeps its stored token.
   */
  readonly initialServers?: readonly Omit<SavedServer, "id">[];
  /**
   * The embedding application's own server addresses (the desktop shell's `local://` and
   * `ssh://`): how typed text becomes one, and which need no token. Its `connectorFor` opens
   * them.
   */
  readonly addresses?: HostAddresses;
  /** Opens transports; default WebSocket. Tests pass an in-memory connector. */
  readonly connectorFor?: ConnectorFor;
  /**
   * Opens a link to outside content (a link in agent output) in the embedding application's
   * own way. Given, clicking such a link calls this and the page opens nothing itself; the
   * desktop shell opens it in the person's default browser after its own checks. Default:
   * a new tab without the opener.
   */
  readonly openLink?: (link: ExternalLink) => void;
  /** Sentences that would be wrong in the embedding application, such as where tokens are kept. */
  readonly wording?: HostWording;
  /** Who the app is in `initialize`; the desktop shell passes kind `desktop`. */
  readonly clientInfo?: ClientInfo;
  readonly backoff?: Partial<Backoff>;
  readonly keepaliveMs?: number;
  /** The features to mount; default every directory under `src/features`. */
  readonly registry?: Registry;
}

function defaultStorage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** Creates the app's services. The caller disposes them with `disposeServices`. */
export function createServices(options: AppOptions = {}): AppServices {
  const storage = options.storage === undefined ? defaultStorage() : options.storage;
  const page = options.pageServer === undefined ? pageServer(window.location) : options.pageServer;
  const servers = new ServerList(
    storage,
    page,
    options.initialServers ?? [],
    options.addresses ?? {},
  );
  // Move the route before the replacement client can subscribe to a session.
  const serverSessions = new ServerSessions(storage, servers);
  const connection = new Connection({
    servers,
    ...(options.connectorFor !== undefined ? { connectorFor: options.connectorFor } : {}),
    ...(options.clientInfo !== undefined ? { clientInfo: options.clientInfo } : {}),
    ...(options.backoff !== undefined ? { backoff: options.backoff } : {}),
    ...(options.keepaliveMs !== undefined ? { keepaliveMs: options.keepaliveMs } : {}),
  });
  const theme = new ThemeStore(
    storage,
    document.documentElement,
    typeof window.matchMedia === "function" ? (q) => window.matchMedia(q) : null,
  );
  return {
    servers,
    connection,
    serverSessions,
    theme,
    layout: new LayoutStore(storage),
    registry: withKeyboardPage(options.registry ?? loadRegistry()),
    keys: new KeyEngine(storage),
    desktop: options.clientInfo?.kind === "desktop",
    host: {
      ...(options.openLink !== undefined ? { openLink: options.openLink } : {}),
      ...(options.wording !== undefined ? { wording: options.wording } : {}),
    },
  };
}

/** Adds Settings > Keyboard to the feature pages (unless a feature took its id). */
function withKeyboardPage(registry: Registry): Registry {
  if (registry.settings.some((p) => p.id === KEYBOARD_SETTINGS.id)) return registry;
  const settings = [...registry.settings, KEYBOARD_SETTINGS].sort(
    (a, b) => (a.order ?? 100) - (b.order ?? 100),
  );
  return { ...registry, settings };
}

export function disposeServices(services: AppServices): void {
  services.keys.dispose();
  services.serverSessions.dispose();
  services.connection.dispose();
  services.servers.dispose();
  services.theme.dispose();
}

const NO_HOST = {};

/** The app on the given services (see `createServices`, or `mount` which does both). */
export function App({
  services,
  strict = true,
}: {
  readonly services: AppServices;
  /** React's StrictMode checks (development builds only). Default true. */
  readonly strict?: boolean;
}) {
  const app = (
    <AppContext.Provider value={services}>
      <HostContext.Provider value={services.host ?? NO_HOST}>
        <ServerFeedProvider>
          <TrustProvider>
            <WorkflowActivityProvider>
              <Frame />
            </WorkflowActivityProvider>
            <KeysRoot desktop={services.desktop === true} />
          </TrustProvider>
        </ServerFeedProvider>
      </HostContext.Provider>
    </AppContext.Provider>
  );
  return strict ? <StrictMode>{app}</StrictMode> : app;
}
