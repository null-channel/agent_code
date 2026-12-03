// An in-memory transport pair, for tests and for embedding a server in the same process.
// Frames are delivered on a microtask, in order, like a network that never reorders.

import type { CloseInfo, Connector, Transport, TransportState } from "./transport.js";
import { TransportEvents } from "./transport.js";

class MemoryTransport implements Transport {
  readonly events = new TransportEvents();
  peer: MemoryTransport | undefined;
  /** Every frame this end sent, for assertions in tests. */
  readonly sent: string[] = [];

  get state(): TransportState {
    return this.events.closed ? "closed" : "open";
  }

  send(text: string): void {
    if (this.events.closed) throw new Error("the transport is closed");
    this.sent.push(text);
    const peer = this.peer;
    queueMicrotask(() => peer?.events.emitMessage(text));
  }

  onMessage(listener: (text: string) => void): () => void {
    return this.events.onMessage(listener);
  }

  onClose(listener: (info: CloseInfo) => void): () => void {
    return this.events.onClose(listener);
  }

  close(reason = "closed"): void {
    if (this.events.closed) return;
    // Frames already sent still arrive before the close, as on a socket.
    const peer = this.peer;
    this.events.emitClose({ by: "local", reason });
    queueMicrotask(() => peer?.events.emitClose({ by: "remote", reason }));
  }
}

/** The two ends of an in-memory connection. */
export interface MemoryPair {
  /** The client's end. */
  readonly client: Transport & { readonly sent: readonly string[] };
  /** The server's end. */
  readonly server: Transport & { readonly sent: readonly string[] };
}

/** Creates a connected pair of in-memory transports. */
export function createMemoryPair(): MemoryPair {
  const client = new MemoryTransport();
  const server = new MemoryTransport();
  client.peer = server;
  server.peer = client;
  return { client, server };
}

/**
 * A connector that opens an in-memory connection for every connect and hands the server's
 * end to `accept`. When `accept` throws, the connect fails with that error, which lets a
 * test refuse connections.
 */
export function memoryConnector(
  accept: (server: Transport, connection: number) => void,
): Connector {
  let count = 0;
  return () => {
    count += 1;
    const pair = createMemoryPair();
    try {
      accept(pair.server, count);
    } catch (error) {
      return Promise.reject(error);
    }
    return Promise.resolve(pair.client);
  };
}
