// A WebSocket transport for browsers (and any runtime with a WHATWG WebSocket). One
// JSON-RPC message per text frame; binary frames are not part of the protocol and are
// dropped.

import type { CloseInfo, Connector, Transport, TransportState } from "./transport.js";
import { TransportEvents } from "./transport.js";

/** The part of the WHATWG `WebSocket` this transport uses. */
export interface WebSocketLike {
  readonly readyState: number;
  send(data: string): void;
  close(code?: number, reason?: string): void;
  onopen: ((ev: unknown) => void) | null;
  onmessage: ((ev: { readonly data: unknown }) => void) | null;
  onclose: ((ev: { readonly code: number; readonly reason: string }) => void) | null;
  onerror: ((ev: unknown) => void) | null;
}

/** A `WebSocket` constructor. */
export type WebSocketConstructor = new (
  url: string,
  protocols?: string | string[],
) => WebSocketLike;

/** Options of `webSocketConnector`. */
export interface WebSocketOptions {
  /** Subprotocols to offer. */
  readonly protocols?: string | string[];
  /** The constructor to use. Defaults to the global `WebSocket`. */
  readonly WebSocket?: WebSocketConstructor;
  /** How long opening may take before the connect fails, in ms. Default 10 000. */
  readonly openTimeoutMs?: number;
}

const OPEN = 1;
/** Close code for a normal closure. */
const NORMAL_CLOSURE = 1000;

class WebSocketTransport implements Transport {
  private readonly events = new TransportEvents();

  constructor(private readonly socket: WebSocketLike) {
    socket.onmessage = (ev) => {
      if (typeof ev.data === "string") this.events.emitMessage(ev.data);
    };
    socket.onclose = (ev) => {
      this.events.emitClose({
        by: "remote",
        reason: ev.reason || `connection closed (code ${ev.code})`,
        code: ev.code,
      });
    };
    socket.onerror = () => {
      // An error is always followed by a close event, which reports it.
    };
  }

  get state(): TransportState {
    return this.events.closed || this.socket.readyState !== OPEN ? "closed" : "open";
  }

  send(text: string): void {
    if (this.state !== "open") throw new Error("the WebSocket is not open");
    this.socket.send(text);
  }

  onMessage(listener: (text: string) => void): () => void {
    return this.events.onMessage(listener);
  }

  onClose(listener: (info: CloseInfo) => void): () => void {
    return this.events.onClose(listener);
  }

  close(reason = "closed by the client"): void {
    if (this.events.closed) return;
    this.events.emitClose({ by: "local", reason, code: NORMAL_CLOSURE });
    try {
      this.socket.close(NORMAL_CLOSURE, reason.slice(0, 120));
    } catch {
      // Already closing.
    }
  }
}

function globalWebSocket(): WebSocketConstructor | undefined {
  const ctor = (globalThis as { WebSocket?: unknown }).WebSocket;
  return typeof ctor === "function" ? (ctor as WebSocketConstructor) : undefined;
}

/**
 * A connector that opens a WebSocket to `url` (for example `ws://127.0.0.1:7341/ws`). In a
 * browser the server checks the page's `Origin`; the token goes in `initialize`, never in
 * the URL.
 */
export function webSocketConnector(url: string, options: WebSocketOptions = {}): Connector {
  return () =>
    new Promise<Transport>((resolve, reject) => {
      const Ctor = options.WebSocket ?? globalWebSocket();
      if (Ctor === undefined) {
        reject(new Error("no WebSocket implementation is available"));
        return;
      }
      let socket: WebSocketLike;
      try {
        socket = new Ctor(url, options.protocols);
      } catch (error) {
        reject(error);
        return;
      }
      let settled = false;
      const timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        try {
          socket.close();
        } catch {
          // Ignore: the socket never opened.
        }
        reject(new Error(`opening ${url} timed out`));
      }, options.openTimeoutMs ?? 10_000);
      socket.onopen = () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(new WebSocketTransport(socket));
      };
      socket.onerror = () => {
        // Followed by onclose, which rejects.
      };
      socket.onclose = (ev) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        reject(new Error(ev.reason || `could not connect to ${url} (code ${ev.code})`));
      };
    });
}
