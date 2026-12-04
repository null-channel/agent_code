// Session subscriptions and the server feed: subscribing, resubscribing after a reconnect,
// a gap or `sync.lost` with the last `seq` seen, and holding durable events that arrive
// while a `session/subscribe` is in flight.

import type {
  AgentListResult,
  AnyEvent,
  Project,
  ProjectListResult,
  SessionId,
  SessionListParams,
  SessionListResult,
  SessionSubscribeParams,
  SessionSubscribeResult,
  SessionSummary,
  SubscribeWindow,
} from "@agentcode/protocol";
import { type Backoff, backoffDelay } from "./backoff.js";
import { isClientError, isRpcError } from "./errors.js";
import { ServerStore } from "./store/server-store.js";
import { SessionStore } from "./store/session-store.js";

/** What subscriptions need from the client. */
export interface Caller {
  /** A call that is not retried after a reconnect (it is redone instead). */
  internalCall(method: string, params: unknown): Promise<unknown>;
  isConnected(): boolean;
  readonly backoff: Backoff;
  readonly random: () => number;
}

/** How many durable events a session holds while its subscribe is in flight. */
const MAX_HELD = 4096;
/** The most `session/list` pages the server feed reads after a (re)connect. */
const MAX_SESSION_PAGES = 100;

/** True for an error that retrying cannot heal. */
function isPermanent(e: unknown): boolean {
  return (
    isRpcError(e, "not_found") || isRpcError(e, "forbidden") || isRpcError(e, "unauthenticated")
  );
}

/** True for an error caused by the connection going away; the reconnect redoes the call. */
function isConnectionLoss(e: unknown): boolean {
  return isClientError(e, "disconnected") || isClientError(e, "closed");
}

type Phase = "idle" | "subscribing" | "live" | "retrying" | "failed";

class SessionSub {
  refs = 1;
  phase: Phase = "idle";
  held: AnyEvent[] = [];
  overflowed = false;
  retries = 0;
  forceSnapshot = false;
  generation = 0;
  timer: ReturnType<typeof setTimeout> | undefined;
  readonly store: SessionStore;

  constructor(
    id: SessionId,
    readonly window: SubscribeWindow | undefined,
  ) {
    this.store = new SessionStore(id);
  }
}

/** Tracks the client's session subscriptions. */
export class SessionSubscriptions {
  private readonly subs = new Map<string, SessionSub>();

  constructor(private readonly caller: Caller) {}

  /** The store of a tracked session. */
  store(id: SessionId): SessionStore | undefined {
    return this.subs.get(id)?.store;
  }

  /** Starts tracking a session (or adds a reference) and returns its store. */
  add(id: SessionId, window?: SubscribeWindow): SessionStore {
    const held = this.subs.get(id);
    if (held !== undefined) {
      held.refs += 1;
      return held.store;
    }
    const sub = new SessionSub(id, window);
    this.subs.set(id, sub);
    this.subscribe(sub);
    return sub.store;
  }

  /** Drops a reference; at zero the session is unsubscribed and forgotten. */
  release(id: SessionId): void {
    const sub = this.subs.get(id);
    if (sub === undefined) return;
    sub.refs -= 1;
    if (sub.refs > 0) return;
    this.subs.delete(id);
    sub.generation += 1;
    if (sub.timer !== undefined) clearTimeout(sub.timer);
    if (this.caller.isConnected()) {
      this.caller.internalCall("session/unsubscribe", { session_id: id }).catch(() => {});
    }
  }

  /** Routes one session event. */
  handleEvent(ev: AnyEvent): void {
    const sub = ev.session_id === undefined ? undefined : this.subs.get(ev.session_id);
    if (sub === undefined) return;
    if (sub.phase === "subscribing") {
      // Ephemeral events are covered by the result; durable ones are filtered against it.
      if (typeof ev.seq !== "number") return;
      if (sub.held.length >= MAX_HELD) {
        sub.held = [];
        sub.overflowed = true;
      } else if (!sub.overflowed) {
        sub.held.push(ev);
      }
      return;
    }
    if (sub.phase !== "live") return;
    if (sub.store.applyEvent(ev) === "needs_resync") this.subscribe(sub);
  }

  /** A connection is up: resubscribe every session with its cursor. */
  connected(): void {
    for (const sub of this.subs.values()) {
      if (sub.phase !== "failed") this.subscribe(sub);
    }
  }

  /** The connection dropped: nothing is live until the next connection. */
  disconnected(): void {
    for (const sub of this.subs.values()) {
      sub.generation += 1;
      if (sub.timer !== undefined) clearTimeout(sub.timer);
      sub.timer = undefined;
      sub.held = [];
      sub.overflowed = false;
      if (sub.phase !== "failed") sub.phase = "idle";
    }
  }

  private subscribe(sub: SessionSub): void {
    if (sub.timer !== undefined) clearTimeout(sub.timer);
    sub.timer = undefined;
    sub.generation += 1;
    sub.held = [];
    sub.overflowed = false;
    if (!this.caller.isConnected()) {
      sub.phase = "idle";
      return;
    }
    const generation = sub.generation;
    sub.phase = "subscribing";
    const params: SessionSubscribeParams = { session_id: sub.store.sessionId };
    const cursor = sub.store.getSnapshot().lastSeq;
    if (!sub.forceSnapshot && cursor !== null) params.after_seq = cursor;
    if (sub.window !== undefined) params.window = sub.window;
    this.caller.internalCall("session/subscribe", params).then(
      (result) => {
        if (generation !== sub.generation) return;
        this.onResult(sub, result as SessionSubscribeResult);
      },
      (error: unknown) => {
        if (generation !== sub.generation) return;
        this.onError(sub, error);
      },
    );
  }

  private onResult(sub: SessionSub, result: SessionSubscribeResult): void {
    const applied = sub.store.applySubscribeResult(result);
    if (applied === "needs_resync" || applied === "not_synced") {
      // A replay with a gap, or one the view cannot use: only a snapshot repairs it. When a
      // snapshot was already asked for and still cannot be used (a result of a mode this
      // version does not know), back off instead of asking again at once, forever.
      if (sub.forceSnapshot) {
        this.retryLater(sub);
        return;
      }
      sub.forceSnapshot = true;
      this.subscribe(sub);
      return;
    }
    sub.forceSnapshot = false;
    sub.retries = 0;
    sub.phase = "live";
    const held = sub.held;
    const overflowed = sub.overflowed;
    sub.held = [];
    sub.overflowed = false;
    const after = sub.store.applyEvents(held);
    if (overflowed || after === "needs_resync") this.subscribe(sub);
  }

  private onError(sub: SessionSub, error: unknown): void {
    if (isConnectionLoss(error)) {
      sub.phase = "idle";
      return;
    }
    if (isPermanent(error) && isRpcError(error)) {
      sub.phase = "failed";
      sub.store.setError(error.code, error.message);
      return;
    }
    this.retryLater(sub);
  }

  private retryLater(sub: SessionSub): void {
    sub.retries += 1;
    sub.phase = "retrying";
    const delay = backoffDelay(this.caller.backoff, sub.retries, this.caller.random);
    sub.timer = setTimeout(() => this.subscribe(sub), delay);
  }
}

/** The server-wide feed and the lists behind it. */
export class ServerFeed {
  readonly store = new ServerStore();
  private refs = 0;
  private generation = 0;
  private retries = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** Events received while the lists load; applied again on top of them. */
  private held: AnyEvent[] = [];

  constructor(private readonly caller: Caller) {}

  /** Adds a reference; the first starts the feed. */
  add(): ServerStore {
    this.refs += 1;
    if (this.refs === 1) this.start();
    return this.store;
  }

  /** Drops a reference; at zero the feed stops. */
  release(): void {
    if (this.refs === 0) return;
    this.refs -= 1;
    if (this.refs > 0) return;
    this.stop();
    if (this.caller.isConnected()) {
      this.caller.internalCall("server/unsubscribe", {}).catch(() => {});
    }
  }

  get active(): boolean {
    return this.refs > 0;
  }

  handleEvent(ev: AnyEvent): void {
    if (this.refs === 0) return;
    if (this.store.getSnapshot().sync === "loading" && this.held.length < MAX_HELD) {
      this.held.push(ev);
    }
    this.store.applyEvent(ev);
  }

  /** Applies a call's answer to the store while the feed runs (`applyServerReply`). */
  applyReply(method: string, result: unknown): void {
    if (this.refs > 0) this.store.applyReply(method, result);
  }

  connected(): void {
    if (this.refs > 0) this.start();
  }

  disconnected(): void {
    this.stop();
  }

  private stop(): void {
    this.generation += 1;
    this.held = [];
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
  }

  private start(): void {
    this.stop();
    if (!this.caller.isConnected()) return;
    const generation = ++this.generation;
    this.store.setLoading();
    this.load().then(
      (lists) => {
        if (generation !== this.generation) return;
        this.retries = 0;
        const held = this.held;
        this.held = [];
        this.store.load(lists, held);
      },
      (error: unknown) => {
        if (generation !== this.generation || isConnectionLoss(error)) return;
        this.retries += 1;
        const delay = backoffDelay(this.caller.backoff, this.retries, this.caller.random);
        this.timer = setTimeout(() => this.start(), delay);
      },
    );
  }

  private async load(): Promise<{
    projects: Project[];
    sessions: SessionSummary[];
    agents: AgentListResult["agents"];
  }> {
    const call = this.caller.internalCall.bind(this.caller);
    // Subscribe first, so nothing that happens while listing is missed.
    await call("server/subscribe", {});
    const [projects, agents, sessions] = await Promise.all([
      call("project/list", {}) as Promise<ProjectListResult>,
      call("agent/list", {}) as Promise<AgentListResult>,
      this.listSessions(),
    ]);
    return { projects: projects.projects, agents: agents.agents, sessions };
  }

  private async listSessions(): Promise<SessionSummary[]> {
    const out: SessionSummary[] = [];
    let cursor: string | undefined;
    for (let page = 0; page < MAX_SESSION_PAGES; page++) {
      const params: SessionListParams = cursor === undefined ? {} : { cursor };
      const r = (await this.caller.internalCall("session/list", params)) as SessionListResult;
      out.push(...r.items);
      if (r.next_cursor === undefined || r.next_cursor === null) break;
      cursor = r.next_cursor;
    }
    return out;
  }
}
