// Renders the whole app against a test server.

import { type RenderResult, render } from "@testing-library/react";
import { App, type AppOptions, createServices, disposeServices } from "../app/App";
import type { ConnectorFor } from "../app/connection/connection";
import type { SavedServer } from "../app/connection/servers";
import type { AppServices } from "../app/context";

export interface RenderAppOptions extends Omit<AppOptions, "connectorFor"> {
  readonly connectorFor: ConnectorFor;
  /** Servers saved in local storage before the app starts. */
  readonly saved?: readonly SavedServer[];
  readonly currentId?: string;
}

export interface RenderedApp extends RenderResult {
  readonly services: AppServices;
}

const live = new Set<AppServices>();

/** Closes every app's connection; run after each test. */
export function disposeAll(): void {
  for (const s of live) disposeServices(s);
  live.clear();
}

export function renderApp(options: RenderAppOptions): RenderedApp {
  if (options.saved !== undefined) {
    window.localStorage.setItem(
      "agentcode.web.servers.v1",
      JSON.stringify({
        servers: options.saved,
        currentId: options.currentId ?? options.saved[0]?.id ?? null,
      }),
    );
  }
  const { saved: _s, currentId: _c, ...rest } = options;
  const services = createServices({
    pageServer: null,
    backoff: { initialMs: 5, maxMs: 20, jitter: false },
    ...rest,
  });
  live.add(services);
  const result = render(<App services={services} strict={false} />);
  return { ...result, services };
}

/** A saved server pointing at the test server. */
export function savedServer(token?: string): SavedServer {
  return {
    id: "s_test",
    name: "devbox",
    url: "ws://devbox.test:7433/ws",
    ...(token !== undefined ? { token } : {}),
  };
}
