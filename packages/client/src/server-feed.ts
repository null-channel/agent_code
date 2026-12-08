// The server feed: `server/subscribe`, then the lists behind it (projects, sessions from
// every machine, agents, machines), kept current from server events. Server events are
// ephemeral, so after a (re)connect everything is listed again, and projects and sessions
// are listed again whenever a machine connects, stops being connected or is removed.

import type {
  AgentListResult,
  AnyEvent,
  Machine,
  MachineChangedData,
  MachineListResult,
  Project,
  ProjectListResult,
  SessionListParams,
  SessionListResult,
  SessionSummary,
} from "@agentcode/protocol";
import { backoffDelay } from "./backoff.js";
import { isRpcError } from "./errors.js";
import { machineById, machineChangeNeedsRelist } from "./store/machines.js";
import { ServerStore } from "./store/server-store.js";
import { type Caller, isConnectionLoss, MAX_HELD } from "./subscriptions.js";

/**
 * A safety stop for `session/list` paging, far above any real list: the server chains its
 * own sessions and each machine's, and the client follows the cursor to the end.
 */
const MAX_SESSION_PAGES = 10_000;

/** The `machine.changed` data of an event, when it is one with a usable machine. */
export function machineChange(ev: AnyEvent): MachineChangedData | undefined {
  if (ev.type !== "machine.changed") return undefined;
  const data = ev.data as Partial<MachineChangedData> | null | undefined;
  const machine = data?.machine;
  if (machine === null || typeof machine !== "object" || typeof machine.id !== "string") {
    return undefined;
  }
  return { machine, removed: data?.removed === true };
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
  /** A machine changed while the lists loaded: list projects and sessions again after. */
  private relistAfterLoad = false;
  /** The relist in flight, if any. */
  private relisting: { held: AnyEvent[] } | undefined;
  /** Another relist was asked for while one was in flight. */
  private relistAgain = false;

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
    const loading = this.store.getSnapshot().sync === "loading";
    if (loading && this.held.length < MAX_HELD) this.held.push(ev);
    if (this.relisting !== undefined && this.relisting.held.length < MAX_HELD) {
      this.relisting.held.push(ev);
    }
    const change = machineChange(ev);
    const relist =
      change !== undefined &&
      machineChangeNeedsRelist(machineById(this.store.getSnapshot(), change.machine.id), change);
    this.store.applyEvent(ev);
    if (change === undefined) return;
    // While loading, `machine/list` may have been read before the change: relist after.
    if (loading) this.relistAfterLoad = true;
    else if (relist) this.relist();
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
    this.relistAfterLoad = false;
    this.relisting = undefined;
    this.relistAgain = false;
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
        if (this.relistAfterLoad) {
          this.relistAfterLoad = false;
          this.relist();
        }
      },
      (error: unknown) => {
        if (generation !== this.generation || isConnectionLoss(error)) return;
        this.retryStart();
      },
    );
  }

  private retryStart(): void {
    this.retries += 1;
    const delay = backoffDelay(this.caller.backoff, this.retries, this.caller.random);
    this.timer = setTimeout(() => this.start(), delay);
  }

  /** Lists projects and sessions again, keeping the rest; one at a time. */
  private relist(): void {
    if (this.relisting !== undefined) {
      this.relistAgain = true;
      return;
    }
    if (!this.caller.isConnected()) return;
    const generation = this.generation;
    const run = { held: [] as AnyEvent[] };
    this.relisting = run;
    this.relistAgain = false;
    const call = this.caller.internalCall.bind(this.caller);
    Promise.all([call("project/list", {}) as Promise<ProjectListResult>, this.listSessions()]).then(
      ([projects, sessions]) => {
        if (generation !== this.generation || this.relisting !== run) return;
        this.relisting = undefined;
        this.store.relist({ projects: projects.projects, sessions }, run.held);
        if (this.relistAgain) this.relist();
      },
      (error: unknown) => {
        if (generation !== this.generation || this.relisting !== run) return;
        this.relisting = undefined;
        if (isConnectionLoss(error)) return;
        // Listing failed: start over with everything, with the feed's own backoff.
        this.retryStart();
      },
    );
  }

  private async load(): Promise<{
    projects: Project[];
    sessions: SessionSummary[];
    agents: AgentListResult["agents"];
    machines: Machine[];
  }> {
    const call = this.caller.internalCall.bind(this.caller);
    // Subscribe first, so nothing that happens while listing is missed.
    await call("server/subscribe", {});
    const [projects, agents, sessions, machines] = await Promise.all([
      call("project/list", {}) as Promise<ProjectListResult>,
      call("agent/list", {}) as Promise<AgentListResult>,
      this.listSessions(),
      this.listMachines(),
    ]);
    return { projects: projects.projects, agents: agents.agents, sessions, machines };
  }

  /** The machines, when the server relays any; empty for a server that does not. */
  private async listMachines(): Promise<Machine[]> {
    if (this.caller.serverCapabilities()?.machines !== true) return [];
    try {
      const r = (await this.caller.internalCall("machine/list", {})) as MachineListResult;
      return Array.isArray(r.machines) ? r.machines : [];
    } catch (error) {
      if (isRpcError(error, "method_not_found") || isRpcError(error, "forbidden")) return [];
      throw error;
    }
  }

  /** Every session, following the cursor to the end (this server's, then each machine's). */
  private async listSessions(): Promise<SessionSummary[]> {
    const out: SessionSummary[] = [];
    const seen = new Set<string>();
    let cursor: string | undefined;
    for (let page = 0; page < MAX_SESSION_PAGES; page++) {
      const params: SessionListParams = cursor === undefined ? {} : { cursor };
      const r = (await this.caller.internalCall("session/list", params)) as SessionListResult;
      out.push(...r.items);
      const next = r.next_cursor;
      // A cursor seen before would loop forever.
      if (next === undefined || next === null || seen.has(next)) break;
      seen.add(next);
      cursor = next;
    }
    return out;
  }
}
