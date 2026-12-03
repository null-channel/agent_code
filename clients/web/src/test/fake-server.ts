// A scripted server over the in-memory transport: it answers the handshake itself (unless
// the test replaces `handshake`) and hands every other request to `handler`.

import { type Connector, memoryConnector, type Transport } from "@agentcode/client";
import type { InitializeResult } from "@agentcode/protocol";

export interface Received {
  readonly conn: number;
  readonly id: number;
  readonly method: string;
  readonly params: Record<string, unknown>;
}

export const INIT_RESULT: InitializeResult = {
  protocol: 1,
  server: { id: "srv_0001", name: "devbox", version: "0.1.0" },
  scopes: ["read", "operate", "admin"],
  capabilities: { workspace: { checkpoints: false, worktrees: false } },
};

/** An error a handler throws to answer with a JSON-RPC error. */
export function rpcError(code: number, message: string): { code: number; message: string } {
  return { code, message };
}

export class FakeServer {
  readonly connector: Connector;
  readonly connections: Transport[] = [];
  readonly received: Received[] = [];
  /** Answers a request: return a result, throw `{code, message}`, or `undefined` to stay silent. */
  handler: (req: Received, server: FakeServer) => unknown = () => ({});
  /** Answers `initialize` and `auth/pair/redeem`. */
  handshake: (req: Received) => unknown = () => INIT_RESULT;
  /** When set, connecting fails with this error. */
  refuse: Error | undefined;

  constructor() {
    this.connector = memoryConnector((t, conn) => {
      if (this.refuse !== undefined) throw this.refuse;
      this.connections.push(t);
      t.onMessage((text) => this.onMessage(t, conn, text));
    });
  }

  /** A `connectorFor` that sends every URL here, recording the URLs asked for. */
  readonly urls: string[] = [];
  readonly connectorFor = (url: string): Connector => {
    this.urls.push(url);
    return this.connector;
  };

  get current(): Transport | undefined {
    return this.connections[this.connections.length - 1];
  }

  requests(method: string): Received[] {
    return this.received.filter((r) => r.method === method);
  }

  send(message: unknown): void {
    const t = this.current;
    if (t !== undefined && t.state === "open") t.send(JSON.stringify(message));
  }

  /** Sends an `event` notification on the latest connection. */
  event(params: unknown): void {
    this.send({ jsonrpc: "2.0", method: "event", params });
  }

  /** Drops the latest connection, as a network failure would. */
  drop(): void {
    this.current?.close("connection reset");
  }

  private onMessage(t: Transport, conn: number, text: string): void {
    const msg = JSON.parse(text) as {
      id?: number;
      method?: string;
      params?: Record<string, unknown>;
    };
    if (typeof msg.method !== "string" || msg.id === undefined) return;
    const req: Received = { conn, id: msg.id, method: msg.method, params: msg.params ?? {} };
    this.received.push(req);
    const isHandshake = req.method === "initialize" || req.method === "auth/pair/redeem";
    let result: unknown;
    try {
      result = isHandshake ? this.handshake(req) : this.handler(req, this);
    } catch (error) {
      t.send(JSON.stringify({ jsonrpc: "2.0", id: msg.id, error }));
      if (req.method === "initialize") t.close("refused");
      return;
    }
    if (result !== undefined && t.state === "open") {
      t.send(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result }));
    }
  }
}
