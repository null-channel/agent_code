// A fake shell for tests: commands answered by handlers, channels as plain objects, events
// emitted by hand, and the message bridge (`link_open`, `link_send`, `link_close`) carried
// over in-memory transports to a test server, the way the Rust bridge carries it to a
// socket. Channel values are delivered asynchronously (on a microtask) and in order.

import { createMemoryPair, type Transport } from "@agentcode/client";
import type { Host, HostChannel } from "../host";
import type { LinkEvent, LinkTarget } from "../transport";

type Handler = (args: Record<string, unknown>) => unknown;

export class FakeHost implements Host {
  readonly handlers = new Map<string, Handler>();
  readonly calls: { command: string; args: Record<string, unknown> }[] = [];
  private readonly listeners = new Map<string, Set<(payload: unknown) => void>>();

  on(command: string, handler: Handler): this {
    this.handlers.set(command, handler);
    return this;
  }

  invoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
    this.calls.push({ command, args });
    const handler = this.handlers.get(command);
    if (handler === undefined) return Promise.reject(`unknown command ${command}`);
    return Promise.resolve().then(() => handler(args) as T);
  }

  channel<T>(onmessage: (value: T) => void): HostChannel<T> {
    return { onmessage };
  }

  listen<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
    const set = this.listeners.get(event) ?? new Set();
    const h = handler as (payload: unknown) => void;
    set.add(h);
    this.listeners.set(event, set);
    return Promise.resolve(() => set.delete(h));
  }

  emit(event: string, payload: unknown): void {
    for (const h of this.listeners.get(event) ?? []) h(payload);
  }

  /** The calls of one command. */
  callsOf(command: string): Record<string, unknown>[] {
    return this.calls.filter((c) => c.command === command).map((c) => c.args);
  }
}

/** One open link, from the test server's point of view. */
export interface FakeLink {
  readonly id: number;
  readonly target: LinkTarget;
  /** The server's end: messages the page sent arrive here; what it sends reaches the page. */
  readonly server: Transport;
}

/**
 * Installs the bridge commands on `host`. `accept` gets every link opened; throwing from it
 * refuses the connection with that message (as the shell does when the server cannot be
 * reached). Messages that are not JSON-RPC objects are refused as the shell refuses them.
 */
export function installBridge(
  host: FakeHost,
  accept: (link: FakeLink) => void,
): { readonly open: Map<number, FakeLink>; readonly events: Map<number, LinkEvent[]> } {
  let next = 0;
  const open = new Map<number, FakeLink>();
  const clients = new Map<number, Transport>();
  const events = new Map<number, LinkEvent[]>();
  host.on("link_open", (args) => {
    const target = args.target as LinkTarget;
    const channel = args.onEvent as HostChannel<LinkEvent>;
    next += 1;
    const id = next;
    const pair = createMemoryPair();
    const link: FakeLink = { id, target, server: pair.server };
    accept(link);
    const log: LinkEvent[] = [];
    events.set(id, log);
    const deliver = (e: LinkEvent) => {
      log.push(e);
      queueMicrotask(() => channel.onmessage(e));
    };
    pair.client.onMessage((text) => deliver({ type: "message", text }));
    pair.client.onClose((info) => {
      if (info.by === "remote") deliver({ type: "closed", by: "remote", reason: info.reason });
      open.delete(id);
      clients.delete(id);
    });
    open.set(id, link);
    clients.set(id, pair.client);
    return id;
  });
  host.on("link_send", (args) => {
    const client = clients.get(args.id as number);
    if (client === undefined) throw "no such connection";
    for (const text of args.messages as string[]) {
      const parsed: unknown = JSON.parse(text);
      if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
        throw "not a JSON-RPC message";
      }
      client.send(text);
    }
  });
  host.on("link_close", (args) => {
    const id = args.id as number;
    const client = clients.get(id);
    client?.close("closed by the page");
    open.delete(id);
    clients.delete(id);
    return client !== undefined;
  });
  return { open, events };
}

/** Lets queued microtasks and zero-delay timers run. */
export function settle(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

export async function waitFor(cond: () => boolean, tries = 400): Promise<void> {
  for (let i = 0; i < tries; i++) {
    if (cond()) return;
    await settle();
  }
  throw new Error("condition not reached");
}
