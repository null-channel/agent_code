// The transport interface: one JSON-RPC message per text frame, in both directions.

/** Where a transport stands. A transport is never reopened: a reconnect opens a new one. */
export type TransportState = "open" | "closed";

/** Why a transport closed. */
export interface CloseInfo {
  /** Who closed it: this side (`close()`) or the peer or network. */
  readonly by: "local" | "remote";
  /** A short description for logs and status lines. */
  readonly reason: string;
  /** The WebSocket close code, when there is one. */
  readonly code?: number;
}

/**
 * One open connection carrying text frames, each holding exactly one JSON-RPC message.
 *
 * Listeners added after a frame arrived do not see it, except that a transport buffers
 * frames that arrive before its first message listener is added, so nothing is lost
 * between opening and wiring up.
 */
export interface Transport {
  /** `open` until either side closes it; then `closed` for good. */
  readonly state: TransportState;
  /** Sends one message as one text frame. Throws when the transport is closed. */
  send(text: string): void;
  /** Adds a listener for incoming frames. Returns a function that removes it. */
  onMessage(listener: (text: string) => void): () => void;
  /**
   * Adds a listener called once when the transport closes. Called at once (on a microtask)
   * when it has already closed. Returns a function that removes it.
   */
  onClose(listener: (info: CloseInfo) => void): () => void;
  /** Closes the transport. Does nothing when already closed. */
  close(reason?: string): void;
}

/**
 * Opens a new transport. Resolves once the transport is open; rejects when it cannot be
 * opened. The client calls it for the first connection and for every reconnect.
 */
export type Connector = () => Promise<Transport>;

/** Shared listener bookkeeping for transport implementations. */
export class TransportEvents {
  private readonly messageListeners = new Set<(text: string) => void>();
  private readonly closeListeners = new Set<(info: CloseInfo) => void>();
  private buffered: string[] | undefined = [];
  private closedWith: CloseInfo | undefined;

  get closed(): boolean {
    return this.closedWith !== undefined;
  }

  onMessage(listener: (text: string) => void): () => void {
    this.messageListeners.add(listener);
    const buffered = this.buffered;
    this.buffered = undefined;
    if (buffered !== undefined && buffered.length > 0) {
      queueMicrotask(() => {
        for (const text of buffered) this.emitMessage(text);
      });
    }
    return () => this.messageListeners.delete(listener);
  }

  onClose(listener: (info: CloseInfo) => void): () => void {
    const closedWith = this.closedWith;
    if (closedWith !== undefined) {
      queueMicrotask(() => listener(closedWith));
      return () => {};
    }
    this.closeListeners.add(listener);
    return () => this.closeListeners.delete(listener);
  }

  emitMessage(text: string): void {
    if (this.closedWith !== undefined) return;
    if (this.buffered !== undefined) {
      this.buffered.push(text);
      return;
    }
    for (const listener of [...this.messageListeners]) listener(text);
  }

  emitClose(info: CloseInfo): void {
    if (this.closedWith !== undefined) return;
    this.closedWith = info;
    const listeners = [...this.closeListeners];
    this.closeListeners.clear();
    this.messageListeners.clear();
    for (const listener of listeners) listener(info);
  }
}
