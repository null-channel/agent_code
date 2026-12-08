// The client: one logical connection to an agentcode server that survives reconnects.
// It runs the handshake, sends typed calls (retried after a reconnect with the same
// idempotency key), resubscribes sessions and the server feed, and keeps their stores.

import type {
  AnyEvent,
  ClientMethodName,
  ClientResult,
  ErrorObject,
  SessionId,
  SessionItemsResult,
  SubscribeWindow,
} from "@agentcode/protocol";
import { CLIENT_METHODS, ERROR_CODES, EVENT_METHOD, PROTOCOL_VERSION } from "@agentcode/protocol";
import {
  type Backoff,
  backoffAllows,
  backoffDelay,
  DEFAULT_BACKOFF,
  newIdempotencyKey,
} from "./backoff.js";
import { type CallOptions, CallTable } from "./calls.js";
import { ClientError, RpcError } from "./errors.js";
import { type Handshake, handshake } from "./handshake.js";
import type { CallArgs, ClientOptions, ConnectionStatus } from "./options.js";
import { machineChange, ServerFeed } from "./server-feed.js";
import type { ServerStore } from "./store/server-store.js";
import type { SessionStore } from "./store/session-store.js";
import { type ReadableStore, ValueStore } from "./store/store.js";
import { type Caller, SessionSubscriptions } from "./subscriptions.js";
import type { Transport } from "./transport/transport.js";

const MUTATING: ReadonlySet<string> = new Set(
  CLIENT_METHODS.filter((m) => m.mutating).map((m) => m.name),
);

/** Methods the client sends itself. */
const RESERVED: ReadonlySet<string> = new Set(["initialize", "auth/pair/redeem"]);

export class AgentClient {
  private readonly options: ClientOptions;
  private readonly calls = new CallTable();
  private readonly statusStore = new ValueStore<ConnectionStatus>({ state: "idle" });
  private readonly sessions: SessionSubscriptions;
  private readonly feed: ServerFeed;
  private readonly notificationListeners = new Set<(method: string, params: unknown) => void>();
  private readonly backoff: Backoff;
  private transport: Transport | undefined;
  /** The transport being handshaken, so `close()` can close it at once. */
  private opening: Transport | undefined;
  private token: string | undefined;
  private pairing: { code: string; key: string } | undefined;
  private connections = 0;
  /** Consecutive failed attempts since the last connection that stayed up. */
  private failures = 0;
  /** The current connection has stayed up for `stableAfterMs`. */
  private stable = false;
  private started = false;
  private closed = false;
  private timers = new Set<ReturnType<typeof setTimeout>>();
  private pingTimer: ReturnType<typeof setInterval> | undefined;

  constructor(options: ClientOptions) {
    this.options = options;
    this.token = options.token;
    if (options.pairingCode !== undefined) {
      this.pairing = { code: options.pairingCode, key: newIdempotencyKey() };
    }
    this.backoff = { ...DEFAULT_BACKOFF, ...options.backoff };
    const caller: Caller = {
      internalCall: (method, params) => this.request(method, params, false, {}),
      isConnected: () => this.transport !== undefined,
      serverCapabilities: () => {
        const s = this.statusStore.getSnapshot();
        return s.state === "connected" ? s.handshake.initialize.capabilities : undefined;
      },
      backoff: this.backoff,
      random: options.random ?? Math.random,
    };
    this.sessions = new SessionSubscriptions(caller);
    this.feed = new ServerFeed(caller);
  }

  /** The connection status, as a store a UI can watch. */
  get status(): ReadableStore<ConnectionStatus> {
    return this.statusStore;
  }

  /** The token in use: the configured one, or the one a pairing code was redeemed for. */
  get currentToken(): string | undefined {
    return this.token;
  }

  /** Starts connecting. Calls made before wait for the connection. */
  start(): void {
    if (this.started || this.closed) return;
    this.started = true;
    void this.connect();
  }

  /** Closes the connection for good. Calls in flight reject with a `closed` error. */
  close(): void {
    if (this.closed) return;
    this.closed = true;
    for (const t of this.timers) clearTimeout(t);
    this.timers.clear();
    this.stopKeepalive();
    const t = this.transport;
    this.transport = undefined;
    this.opening?.close("closed by the client");
    this.opening = undefined;
    this.sessions.disconnected();
    this.feed.disconnected();
    t?.close("closed by the client");
    this.calls.failAll(new ClientError("closed", "the client was closed"));
    this.statusStore.set({ state: "closed" });
  }

  /**
   * Calls method `M` with typed params and result. A mutating call carries an idempotency
   * key (generated unless given) and is sent again after a reconnect, so it acts once.
   * Rejects with an `RpcError` for a protocol error, or a `ClientError` of kind `timeout`,
   * `cancelled`, `closed` or `too_large`.
   */
  call<M extends ClientMethodName>(method: M, ...args: CallArgs<M>): Promise<ClientResult<M>> {
    const [params, options = {}] = args;
    return this.callRaw(method, params, options) as Promise<ClientResult<M>>;
  }

  /** Calls any method by name, untyped. Mutating methods get an idempotency key like `call`. */
  callRaw(method: string, params?: unknown, options: CallOptions = {}): Promise<unknown> {
    if (RESERVED.has(method)) {
      return Promise.reject(new ClientError("protocol", `${method} is sent by the client itself`));
    }
    let p = params ?? {};
    if (MUTATING.has(method) && typeof p === "object" && p !== null && !Array.isArray(p)) {
      const held = (p as { idempotency_key?: unknown }).idempotency_key;
      const key = options.idempotencyKey ?? (typeof held === "string" ? held : newIdempotencyKey());
      p = { ...p, idempotency_key: key };
    }
    const sessionId = (p as { session_id?: unknown }).session_id;
    return this.request(method, p, true, options).then((result) => {
      if (typeof sessionId === "string") {
        this.sessions.store(sessionId as SessionId)?.applyReply(method, result);
      }
      this.feed.applyReply(method, result);
      return result;
    });
  }

  /**
   * Subscribes to a session and returns its store. Calling it again for the same session
   * returns the same store and adds a reference; `releaseSession` drops one.
   */
  session(id: SessionId, window?: SubscribeWindow): SessionStore {
    return this.sessions.add(id, window);
  }

  /** Drops a reference to a session; at zero it is unsubscribed. */
  releaseSession(id: SessionId): void {
    this.sessions.release(id);
  }

  /**
   * Loads one page of older items of a subscribed session into its store. Resolves false
   * when nothing older exists.
   */
  async loadOlder(id: SessionId, limit?: number, options?: CallOptions): Promise<boolean> {
    const store = this.sessions.store(id);
    const params = store?.olderPageParams(limit);
    if (store === undefined || params === undefined) return false;
    const page = (await this.request(
      "session/items",
      params,
      true,
      options ?? {},
    )) as SessionItemsResult;
    store.applyPage(page);
    return true;
  }

  /** Starts the server feed (projects, sessions, agents) and returns its store. Counted like `session`. */
  server(): ServerStore {
    return this.feed.add();
  }

  /** Drops a reference to the server feed; at zero it stops. */
  releaseServer(): void {
    this.feed.release();
  }

  /** Listens to every notification (`event` included). Returns a function that removes it. */
  onNotification(listener: (method: string, params: unknown) => void): () => void {
    this.notificationListeners.add(listener);
    return () => this.notificationListeners.delete(listener);
  }

  private request(
    method: string,
    params: unknown,
    retry: boolean,
    options: CallOptions,
  ): Promise<unknown> {
    if (this.closed || this.isStopped()) {
      return Promise.reject(new ClientError("closed", "the client is not running"));
    }
    if (!retry && this.transport === undefined) {
      return Promise.reject(new ClientError("disconnected", "not connected"));
    }
    const promise = this.calls.add(
      method,
      params,
      retry,
      options,
      this.options.callTimeoutMs ?? 30_000,
    );
    this.flush();
    return promise;
  }

  private isStopped(): boolean {
    const s = this.statusStore.getSnapshot();
    return s.state === "disconnected" && s.retryInMs === null;
  }

  private flush(): void {
    const t = this.transport;
    if (t === undefined) return;
    for (const text of this.calls.takeUnsent(this.connections)) {
      try {
        t.send(text);
      } catch {
        // The close handler reconnects and resends.
        return;
      }
    }
  }

  private later(ms: number, f: () => void): void {
    const timer = setTimeout(() => {
      this.timers.delete(timer);
      f();
    }, ms);
    this.timers.add(timer);
  }

  private async connect(): Promise<void> {
    if (this.closed) return;
    this.statusStore.set({ state: "connecting", attempt: this.failures + 1 });
    const timeoutMs = this.options.handshakeTimeoutMs ?? 10_000;
    let transport: Transport | undefined;
    let hs: Handshake;
    try {
      transport = await withTimeout(this.options.connect(), timeoutMs, "connecting");
      if (this.closed) {
        transport.close("closed by the client");
        return;
      }
      this.opening = transport;
      hs = await handshake({
        transport,
        connection: this.connections + 1,
        client: this.options.client,
        protocol: this.options.protocol ?? PROTOCOL_VERSION,
        capabilities: this.options.capabilities ?? {},
        token: this.token,
        pairing: this.pairing,
        nextId: () => this.calls.allocateId(),
        timeoutMs,
      });
    } catch (error) {
      this.opening = undefined;
      transport?.close("handshake failed");
      if (this.closed) return;
      const reason = error instanceof Error ? error.message : String(error);
      if (
        error instanceof RpcError ||
        (error instanceof ClientError && error.kind === "protocol")
      ) {
        this.stop(reason);
      } else {
        this.retry(reason);
      }
      return;
    }
    this.opening = undefined;
    if (this.closed) {
      transport.close("closed by the client");
      return;
    }
    if (hs.paired !== undefined) {
      this.token = hs.paired.secret;
      this.pairing = undefined;
      this.options.onPaired?.(hs.paired);
    }
    this.attach(transport, hs);
  }

  private attach(transport: Transport, hs: Handshake): void {
    this.connections = hs.connection;
    this.transport = transport;
    const connection = hs.connection;
    transport.onMessage((text) => this.receive(text));
    transport.onClose((info) => this.dropped(connection, info.reason));
    // The status is for display: it never carries the token a pairing code was redeemed for.
    const shown: Handshake = { connection: hs.connection, initialize: hs.initialize };
    this.statusStore.set({ state: "connected", handshake: shown });
    this.stable = false;
    this.later(this.options.stableAfterMs ?? 10_000, () => {
      if (this.connections === connection && this.transport !== undefined) {
        this.failures = 0;
        this.stable = true;
      }
    });
    this.startKeepalive(connection);
    this.flush();
    this.sessions.connected();
    this.feed.connected();
  }

  private dropped(connection: number, reason: string): void {
    if (this.closed || connection !== this.connections || this.transport === undefined) return;
    this.transport = undefined;
    this.stopKeepalive();
    this.calls.disconnected();
    this.sessions.disconnected();
    this.feed.disconnected();
    // A connection that dropped before it was stable counts as a failed attempt.
    this.retry(reason, !this.stable);
  }

  private retry(reason: string, failed = true): void {
    if (failed) this.failures += 1;
    if (!backoffAllows(this.backoff, this.failures)) {
      this.stop(reason);
      return;
    }
    const delay = backoffDelay(this.backoff, Math.max(this.failures, 1), this.options.random);
    this.statusStore.set({
      state: "disconnected",
      reason,
      retryInMs: delay,
      attempt: this.failures,
    });
    this.later(delay, () => void this.connect());
  }

  private stop(reason: string): void {
    this.statusStore.set({
      state: "disconnected",
      reason,
      retryInMs: null,
      attempt: this.failures,
    });
    this.calls.failAll(new ClientError("closed", `the client stopped: ${reason}`));
  }

  private receive(text: string): void {
    let msg: unknown;
    try {
      msg = JSON.parse(text);
    } catch {
      return;
    }
    for (const m of Array.isArray(msg) ? msg : [msg]) this.dispatch(m);
  }

  private dispatch(msg: unknown): void {
    if (msg === null || typeof msg !== "object") return;
    const m = msg as {
      id?: unknown;
      method?: unknown;
      params?: unknown;
      result?: unknown;
      error?: ErrorObject;
    };
    if (typeof m.method === "string") {
      if (m.id !== undefined && m.id !== null) {
        this.replyUnsupported(m.id, m.method);
        return;
      }
      this.notify(m.method, m.params);
      return;
    }
    if ("result" in m || m.error !== undefined) this.calls.settle(m.id, m.result, m.error);
  }

  private notify(method: string, params: unknown): void {
    for (const listener of [...this.notificationListeners]) listener(method, params);
    if (method !== EVENT_METHOD || params === null || typeof params !== "object") return;
    const ev = params as AnyEvent;
    if (typeof ev.session_id === "string") {
      this.sessions.handleEvent(ev);
      return;
    }
    this.feed.handleEvent(ev);
    const change = machineChange(ev);
    if (change !== undefined) this.sessions.machineChanged(change);
  }

  /** The server sends no requests in protocol version 1 (section 9 reserves them). */
  private replyUnsupported(id: unknown, method: string): void {
    const error = { code: ERROR_CODES.method_not_found, message: `unsupported method ${method}` };
    try {
      this.transport?.send(JSON.stringify({ jsonrpc: "2.0", id, error }));
    } catch {
      // Dropped connection; nothing to answer.
    }
  }

  private startKeepalive(connection: number): void {
    const every = this.options.keepaliveMs;
    if (every === undefined || every <= 0) return;
    let waiting = false;
    this.pingTimer = setInterval(() => {
      if (this.connections !== connection) return;
      if (waiting) {
        this.transport?.close("keepalive ping unanswered");
        return;
      }
      waiting = true;
      this.request("ping", {}, false, { timeoutMs: 0 }).then(
        () => {
          waiting = false;
        },
        (error: unknown) => {
          // An error reply is still an answer: the connection is alive.
          if (error instanceof RpcError) waiting = false;
        },
      );
    }, every);
  }

  private stopKeepalive(): void {
    if (this.pingTimer !== undefined) clearInterval(this.pingTimer);
    this.pingTimer = undefined;
  }
}

function withTimeout<T>(p: Promise<T>, ms: number, what: string): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new ClientError("timeout", `${what} timed out after ${ms} ms`));
      // A transport that opens after the timeout is closed at once.
      p.then(
        (t) => (t as { close?: (r: string) => void }).close?.("timed out"),
        () => {},
      );
    }, ms);
    p.then(
      (v) => {
        clearTimeout(timer);
        resolve(v);
      },
      (e: unknown) => {
        clearTimeout(timer);
        reject(e);
      },
    );
  });
}
