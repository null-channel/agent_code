// A `Transport` for `@agentcode/client` over the shell's message bridge: one link per
// connection, opened with `link_open` (the shell connects to the local socket, runs ssh or
// dials a WebSocket server),
// messages from the server arriving on a channel, messages to it sent with `link_send`.
//
// Sends are batched: while one `link_send` is in flight, further messages queue and go in
// the next call, so they reach the server in the order they were sent. Closing waits for
// queued messages to go out, then closes the link, as a socket would.

import type { CloseInfo, Connector, Transport, TransportState } from "@agentcode/client";
import { errorText, type Host } from "./host";

/**
 * What the shell connects to on the page's behalf: everything. The page has no network
 * access of its own (its content security policy allows only the shell), and the shell
 * reaches a WebSocket server outside the saved list only for a check (see
 * src-tauri/src/server_check.rs).
 */
export type LinkTarget =
  | { readonly kind: "local" }
  | { readonly kind: "ssh"; readonly host: string }
  | { readonly kind: "web_socket"; readonly url: string };

/** What arrives on a link's channel (see `LinkEvent` in src-tauri/src/bridge.rs). */
export type LinkEvent =
  | { readonly type: "message"; readonly text: string }
  | { readonly type: "closed"; readonly by: "local" | "remote"; readonly reason: string };

/** The protocol's size limit for one message, in bytes (ac_protocol::framing). */
export const MAX_MESSAGE_BYTES = 16 * 1024 * 1024;

function byteLength(text: string): number {
  // Cheap bounds first: UTF-16 length is at most the UTF-8 length, and UTF-8 is at most
  // three bytes per UTF-16 unit.
  if (text.length * 3 <= MAX_MESSAGE_BYTES) return text.length;
  return new TextEncoder().encode(text).length;
}

class LinkTransport implements Transport {
  private id: number | null = null;
  private readonly messageListeners = new Set<(text: string) => void>();
  private readonly closeListeners = new Set<(info: CloseInfo) => void>();
  /** Frames that arrived before the first message listener. */
  private buffered: string[] | null = [];
  private closedWith: CloseInfo | null = null;
  private queue: string[] = [];
  private sending: Promise<void> | null = null;
  private closeRequested = false;

  constructor(private readonly host: Host) {}

  get state(): TransportState {
    return this.closedWith === null ? "open" : "closed";
  }

  /** Called once `link_open` answered. */
  attach(id: number): void {
    this.id = id;
    if (this.closeRequested) void this.finishClose();
    else this.pump();
  }

  /** A value from the link's channel. */
  receive(event: LinkEvent): void {
    if (event.type === "message") this.emitMessage(event.text);
    else this.emitClose({ by: "remote", reason: event.reason });
  }

  send(text: string): void {
    if (this.closedWith !== null) throw new Error("the connection is closed");
    const len = byteLength(text);
    if (len > MAX_MESSAGE_BYTES) {
      throw new Error(`the message is ${len} bytes, over the ${MAX_MESSAGE_BYTES} byte limit`);
    }
    this.queue.push(text);
    this.pump();
  }

  onMessage(listener: (text: string) => void): () => void {
    this.messageListeners.add(listener);
    const buffered = this.buffered;
    this.buffered = null;
    if (buffered !== null && buffered.length > 0) {
      queueMicrotask(() => {
        for (const text of buffered) this.emitMessage(text);
      });
    }
    return () => this.messageListeners.delete(listener);
  }

  onClose(listener: (info: CloseInfo) => void): () => void {
    const closed = this.closedWith;
    if (closed !== null) {
      queueMicrotask(() => listener(closed));
      return () => {};
    }
    this.closeListeners.add(listener);
    return () => this.closeListeners.delete(listener);
  }

  close(reason = "closed by the client"): void {
    if (this.closedWith !== null) return;
    this.closeRequested = true;
    this.emitClose({ by: "local", reason });
    if (this.id !== null) void this.finishClose();
  }

  /** Sends what is queued, one `link_send` at a time. */
  private pump(): void {
    if (this.sending !== null || this.id === null || this.queue.length === 0) return;
    const id = this.id;
    const batch = this.queue;
    this.queue = [];
    this.sending = this.host
      .invoke<void>("link_send", { id, messages: batch })
      .then(
        () => {},
        (error: unknown) => {
          this.queue = [];
          this.emitClose({ by: "remote", reason: errorText(error) });
          // The shell may still hold the link (a refused message leaves it open): close it,
          // or the server keeps a connection nobody reads.
          if (this.id === id) {
            this.id = null;
            this.host.invoke("link_close", { id }).catch(() => {});
          }
        },
      )
      .finally(() => {
        this.sending = null;
        if (this.closedWith === null) this.pump();
      });
  }

  /** After a local close: lets what was queued go out, then closes the link. */
  private async finishClose(): Promise<void> {
    const id = this.id;
    if (id === null) return;
    this.id = null;
    // Messages queued before the close still go, in order.
    while (this.sending !== null || this.queue.length > 0) {
      if (this.sending !== null) await this.sending;
      if (this.queue.length > 0) {
        const batch = this.queue;
        this.queue = [];
        await this.host.invoke("link_send", { id, messages: batch }).catch(() => {});
      }
    }
    await this.host.invoke("link_close", { id }).catch(() => {});
  }

  private emitMessage(text: string): void {
    if (this.closedWith !== null) return;
    if (this.buffered !== null) {
      this.buffered.push(text);
      return;
    }
    for (const listener of [...this.messageListeners]) listener(text);
  }

  private emitClose(info: CloseInfo): void {
    if (this.closedWith !== null) return;
    this.closedWith = info;
    const listeners = [...this.closeListeners];
    this.closeListeners.clear();
    this.messageListeners.clear();
    for (const listener of listeners) listener(info);
  }
}

/**
 * A connector that opens a new link to `target` for every connect (the client calls it for
 * the first connection and each reconnect). Rejects with the shell's reason when the target
 * cannot be reached, for example "no server is running and the agentcode program was not
 * found".
 */
export function linkConnector(host: Host, target: LinkTarget): Connector {
  return async () => {
    const transport = new LinkTransport(host);
    const channel = host.channel<LinkEvent>((event) => transport.receive(event));
    let id: number;
    try {
      id = await host.invoke<number>("link_open", { target, onEvent: channel });
    } catch (error) {
      throw new Error(errorText(error));
    }
    transport.attach(id);
    return transport;
  };
}
