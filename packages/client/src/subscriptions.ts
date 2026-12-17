// Session subscriptions: subscribing, resubscribing after a reconnect, a gap or
// `sync.lost` with the last `seq` seen, holding durable events that arrive while a
// `session/subscribe` is in flight, and waiting for a machine that is not connected
// (`unavailable`) until `machine.changed` says it is.

import type {
  AnyEvent,
  MachineChangedData,
  MachineId,
  ServerCapabilities,
  SessionId,
  SessionSubscribeParams,
  SessionSubscribeResult,
  SubscribeWindow,
} from "@agentcode/protocol";
import { type Backoff, backoffDelay } from "./backoff.js";
import { isClientError, isRpcError, isUnavailable, unavailableMachine } from "./errors.js";
import { SessionStore } from "./store/session-store.js";

/** What subscriptions need from the client. */
export interface Caller {
  /** A call that is not retried after a reconnect (it is redone instead). */
  internalCall(method: string, params: unknown): Promise<unknown>;
  isConnected(): boolean;
  /** The capabilities the server gave in `initialize` on the current connection. */
  serverCapabilities(): ServerCapabilities | undefined;
  readonly backoff: Backoff;
  readonly random: () => number;
}

/** How many durable events a session holds while its subscribe is in flight. */
export const MAX_HELD = 4096;

/** True for an error that retrying cannot heal. */
function isPermanent(e: unknown): boolean {
  return (
    isRpcError(e, "not_found") || isRpcError(e, "forbidden") || isRpcError(e, "unauthenticated")
  );
}

/** True for an error caused by the connection going away; the reconnect redoes the call. */
export function isConnectionLoss(e: unknown): boolean {
  return isClientError(e, "disconnected") || isClientError(e, "closed");
}

/** `unreachable`: the session's machine is not connected; waiting for `machine.changed`. */
type Phase = "idle" | "subscribing" | "live" | "retrying" | "failed" | "unreachable";

class SessionSub {
  refs = 1;
  phase: Phase = "idle";
  held: AnyEvent[] = [];
  overflowed = false;
  retries = 0;
  forceSnapshot = false;
  generation = 0;
  timer: ReturnType<typeof setTimeout> | undefined;
  /** In phase `unreachable`: the machine waited for; null when the error named none. */
  waitingFor: MachineId | null = null;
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
      // Additional limit windows can follow the reply in the same transport
      // batch, before its promise resolves. The snapshot only covers one.
      if (typeof ev.seq !== "number" && ev.type !== "rate_limit.updated") return;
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

  /**
   * A machine's status changed (`machine.changed`): sessions waiting for it subscribe
   * again once it is connected. Those whose error named no machine try at any connect.
   */
  machineChanged(change: MachineChangedData): void {
    if (change.removed || change.machine.status !== "connected") return;
    for (const sub of this.subs.values()) {
      if (sub.phase !== "unreachable") continue;
      if (sub.waitingFor === null || sub.waitingFor === change.machine.id) this.subscribe(sub);
    }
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
    sub.waitingFor = null;
    sub.store.setUnreachable(undefined);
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
    if (isUnavailable(error)) {
      // The machine is not connected: no timer; `machineChanged` or a reconnect tries again.
      sub.phase = "unreachable";
      sub.waitingFor = unavailableMachine(error) ?? null;
      sub.store.setUnreachable(sub.waitingFor);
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
