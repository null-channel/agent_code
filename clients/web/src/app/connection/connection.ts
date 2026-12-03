// One live connection: the `AgentClient` for the current server. When the current server,
// its URL or its token changes, the old client is closed and a new one started. `retry()`
// starts a fresh client for the same server (after the client stopped for good, for example
// when its token was refused).

import {
  AgentClient,
  type Backoff,
  type Connector,
  type ReadableStore,
  ValueStore,
  webSocketConnector,
} from "@agentcode/client";
import type { ClientInfo } from "@agentcode/protocol";
import { APP_VERSION } from "../version";
import type { SavedServer, ServerList } from "./servers";

/** Opens a transport to a saved server. Tests pass an in-memory connector. */
export type ConnectorFor = (url: string) => Connector;

/** How the app connects. */
export interface ConnectionOptions {
  readonly servers: ServerList;
  /** Defaults to `webSocketConnector(url)`. */
  readonly connectorFor?: ConnectorFor;
  /** Who the app is, in `initialize`. Defaults to `agentcode.web`, kind `web`. */
  readonly clientInfo?: ClientInfo;
  /** Reconnect backoff for the clients this makes. */
  readonly backoff?: Partial<Backoff>;
  /** Keepalive ping interval in ms; off when undefined. */
  readonly keepaliveMs?: number;
}

export const DEFAULT_CLIENT_INFO: ClientInfo = {
  name: "agentcode.web",
  version: APP_VERSION,
  kind: "web",
};

function keyOf(server: SavedServer | null): string {
  return server === null ? "" : JSON.stringify([server.id, server.url, server.token ?? null]);
}

/** The current server's client, as a store a UI can watch. */
export class Connection implements ReadableStore<AgentClient | null> {
  private readonly value = new ValueStore<AgentClient | null>(null);
  private key = "";
  private readonly unsubscribe: () => void;
  private disposed = false;
  readonly connectorFor: ConnectorFor;
  readonly clientInfo: ClientInfo;

  constructor(private readonly options: ConnectionOptions) {
    this.connectorFor = options.connectorFor ?? ((url) => webSocketConnector(url));
    this.clientInfo = options.clientInfo ?? DEFAULT_CLIENT_INFO;
    this.unsubscribe = options.servers.subscribe(() => this.sync());
    this.sync();
  }

  readonly getSnapshot = (): AgentClient | null => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  /** The server the client is for. */
  get server(): SavedServer | null {
    return this.options.servers.current();
  }

  /** Closes the current client and starts a new one for the same server. */
  retry(): void {
    if (this.disposed) return;
    this.replace(this.options.servers.current());
  }

  /** Closes the client for good. */
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.unsubscribe();
    this.getSnapshot()?.close();
    this.value.set(null);
  }

  private sync(): void {
    if (this.disposed) return;
    const server = this.options.servers.current();
    const key = keyOf(server);
    if (key === this.key) return;
    this.replace(server);
  }

  private replace(server: SavedServer | null): void {
    this.key = keyOf(server);
    const old = this.getSnapshot();
    if (server === null) {
      this.value.set(null);
      old?.close();
      return;
    }
    const client = new AgentClient({
      connect: this.connectorFor(server.url),
      client: this.clientInfo,
      ...(server.token !== undefined ? { token: server.token } : {}),
      ...(this.options.backoff !== undefined ? { backoff: this.options.backoff } : {}),
      ...(this.options.keepaliveMs !== undefined ? { keepaliveMs: this.options.keepaliveMs } : {}),
    });
    client.start();
    // Publish the new client first, so the UI moves its subscriptions over, then close the
    // old one.
    this.value.set(client);
    old?.close();
  }
}

/** What checking a server produced. */
export interface CheckedServer {
  /** The token to store: the one given, or the one a pairing code was redeemed for. */
  readonly token: string | undefined;
  /** The server's own name, from `initialize`. */
  readonly serverName: string;
}

/**
 * Connects once to `url` with a token or a pairing code and closes again. Resolves with the
 * token to keep (a pairing code is redeemed for one) and the server's name; rejects with the
 * reason the server refused or could not be reached. Aborting `signal` closes the
 * connection and rejects.
 */
export function checkServer(
  url: string,
  auth: { readonly token?: string; readonly pairingCode?: string },
  connectorFor: ConnectorFor,
  clientInfo: ClientInfo = DEFAULT_CLIENT_INFO,
  timeoutMs = 15_000,
  signal?: AbortSignal,
): Promise<CheckedServer> {
  if (signal?.aborted === true) return Promise.reject(new Error("cancelled"));
  const client = new AgentClient({
    connect: connectorFor(url),
    client: clientInfo,
    ...(auth.token !== undefined && auth.token !== "" ? { token: auth.token } : {}),
    ...(auth.pairingCode !== undefined && auth.pairingCode !== ""
      ? { pairingCode: auth.pairingCode }
      : {}),
    backoff: { maxAttempts: 1 },
    handshakeTimeoutMs: timeoutMs,
  });
  return new Promise<CheckedServer>((resolve, reject) => {
    let done = false;
    const finish = (f: () => void) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      off();
      signal?.removeEventListener("abort", onAbort);
      f();
      client.close();
    };
    const timer = setTimeout(
      () => finish(() => reject(new Error("the server did not answer in time"))),
      timeoutMs + 1_000,
    );
    const check = () => {
      const s = client.status.getSnapshot();
      if (s.state === "connected") {
        const serverName = s.handshake.initialize.server.name;
        finish(() => resolve({ token: client.currentToken, serverName }));
      } else if (s.state === "disconnected") {
        finish(() => reject(new Error(s.reason)));
      }
    };
    // Cancelling (the dialog closed) closes the connection at once.
    const onAbort = () => finish(() => reject(new Error("cancelled")));
    signal?.addEventListener("abort", onAbort);
    const off = client.status.subscribe(check);
    client.start();
    check();
  });
}
