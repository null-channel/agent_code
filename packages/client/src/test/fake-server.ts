// A scripted test server over in-memory transports: it answers `initialize` by itself and
// hands every other request to the test.

import type { InitializeResult } from "@agentcode/protocol";
import { memoryConnector } from "../transport/memory.js";
import type { Connector, Transport } from "../transport/transport.js";
import { settle } from "./replay-server.js";

export interface Received {
  readonly conn: number;
  readonly id: number;
  readonly method: string;
  readonly params: Record<string, unknown>;
}

export const INIT_RESULT: InitializeResult = {
  protocol: 1,
  server: { id: "srv_0001", name: "agentcode", version: "0.1.0" },
  scopes: ["read", "operate", "admin"],
  capabilities: { workspace: { checkpoints: false, worktrees: false } },
};

export class FakeServer {
  readonly connector: Connector;
  readonly connections: Transport[] = [];
  readonly received: Received[] = [];
  /** Answers a request: return a result, throw `{code, message, data?}`, or `undefined` to stay silent. */
  handler: (req: Received, server: FakeServer) => unknown = () => ({});
  /** Answers `initialize` (and `auth/pair/redeem`). */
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

  /** The latest connection. */
  get current(): Transport | undefined {
    return this.connections[this.connections.length - 1];
  }

  /** Requests of a method, in order. */
  requests(method: string): Received[] {
    return this.received.filter((r) => r.method === method);
  }

  /** Sends a message on the latest connection. */
  send(message: unknown): void {
    this.current?.send(JSON.stringify(message));
  }

  /** Sends an `event` notification. */
  event(params: unknown): void {
    this.send({ jsonrpc: "2.0", method: "event", params });
  }

  reply(id: number, result: unknown): void {
    this.send({ jsonrpc: "2.0", id, result });
  }

  /** Drops the latest connection, as a network failure would. */
  drop(): void {
    this.current?.close("dropped by the test");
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
      return;
    }
    if (result !== undefined && t.state === "open") {
      t.send(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result }));
    }
  }
}

/** Waits until `cond` holds, letting queued work run; fails after `tries` rounds. */
export async function waitFor(cond: () => boolean, tries = 200): Promise<void> {
  for (let i = 0; i < tries; i++) {
    if (cond()) return;
    await settle();
  }
  throw new Error("condition not reached");
}

export const CLIENT_INFO = { name: "agentcode.test", version: "0.1.0", kind: "web" } as const;
