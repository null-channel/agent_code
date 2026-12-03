// Starting the desktop app in the window: ask the shell what it found, load the server list
// and settings, show the "missing program" screen when needed, then mount the web app with
// the desktop's storage, transports, client identity, link opener, wording and feature.

import {
  App,
  type AppOptions,
  type AppServices,
  createServices,
  disposeServices,
} from "@agentcode/web";
import { createRoot } from "react-dom/client";
import { type DesktopContext, type DesktopInfo, Prefs } from "./context";
import { DesktopReactContext, withDesktopFeature } from "./feature";
import { errorText, type Host } from "./host";
import { LinkOpener } from "./links";
import { MissingBinary } from "./missing";
import { desktopAddresses, desktopConnectorFor, LOCAL_NAME, LOCAL_URL } from "./servers";
import { DesktopStorage, SERVERS_KEY } from "./storage";
import { linkConnector } from "./transport";
import { desktopWording } from "./wording";

/** The shell's event for a clicked notification (`OPEN_SESSION_EVENT` in notify.rs). */
export const OPEN_SESSION_EVENT = "agentcode://open-session";

export interface BootOptions {
  readonly host: Host;
  readonly element: HTMLElement;
  /** Overrides for tests: backoff, React strict mode. */
  readonly backoff?: AppOptions["backoff"];
  readonly strict?: boolean;
}

export interface Booted {
  readonly services: AppServices;
  readonly context: DesktopContext;
  readonly unmount: () => void;
}

/** Whether a local server answers (or can be started). Null when it does, else the reason. */
export async function probeLocal(host: Host): Promise<string | null> {
  try {
    const transport = await linkConnector(host, { kind: "local" })();
    transport.close("checked");
    return null;
  } catch (error) {
    return errorText(error);
  }
}

/** Opens a session from a clicked notification. */
export function openSession(services: AppServices, serverId: string, sessionId: string): void {
  services.servers.setCurrent(serverId);
  window.location.hash = `#/s/${encodeURIComponent(sessionId)}`;
}

function showMissing(element: HTMLElement, info: DesktopInfo, reason: string): Promise<void> {
  return new Promise((resolve) => {
    const root = createRoot(element);
    root.render(
      <MissingBinary
        info={info}
        reason={reason}
        onContinue={() => {
          root.unmount();
          resolve();
        }}
      />,
    );
  });
}

/** Starts the app in `element`. */
export async function boot(options: BootOptions): Promise<Booted> {
  const { host, element } = options;
  // The server list first: loading it waits for the credential store's check, after which
  // `desktop_info` says where tokens went.
  const storage = await DesktopStorage.load(host);
  const info = await host.invoke<DesktopInfo>("desktop_info");
  if (info.binary === null) {
    const reason = await probeLocal(host);
    if (reason !== null) await showMissing(element, info, reason);
  }
  const links = new LinkOpener(host);
  const services = createServices({
    storage: storage as unknown as Storage,
    pageServer: null,
    initialServers: [{ name: LOCAL_NAME, url: LOCAL_URL }],
    addresses: desktopAddresses,
    connectorFor: desktopConnectorFor(host, () => storage.flush()),
    openLink: links.open,
    wording: desktopWording(info),
    clientInfo: { name: "agentcode.desktop", version: info.version, kind: "desktop" },
    ...(options.backoff !== undefined ? { backoff: options.backoff } : {}),
  });
  // The list may have gained "This computer" on the way in; keep it from the first launch.
  const list = JSON.stringify(services.servers.getSnapshot());
  if (list !== storage.getItem(SERVERS_KEY)) storage.setItem(SERVERS_KEY, list);
  const context: DesktopContext = {
    host,
    services,
    info,
    prefs: new Prefs(storage),
    storage,
    links,
  };
  const withDesktop: AppServices = {
    ...services,
    registry: withDesktopFeature(services.registry),
  };
  const root = createRoot(element);
  root.render(
    <DesktopReactContext.Provider value={context}>
      <App services={withDesktop} strict={options.strict ?? true} />
    </DesktopReactContext.Provider>,
  );
  const unlisten = host
    .listen<{ serverId: string; sessionId: string }>(OPEN_SESSION_EVENT, (p) =>
      openSession(services, p.serverId, p.sessionId),
    )
    .catch(() => () => {});
  return {
    services: withDesktop,
    context,
    unmount: () => {
      root.unmount();
      disposeServices(services);
      void unlisten.then((stop) => stop());
    },
  };
}
