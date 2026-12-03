// An in-memory host for testing a driver without a process: it runs `serveDriver` on a channel
// pair, speaks real JSON lines to it, collects `driver/event` notifications, and checks each
// session's event sequence.

import type {
  DriverEvent,
  DriverEventParams,
  DriverMethodName,
  DriverMethods,
  ErrorObject,
} from "@agentcode/protocol";
import { channelPair, type MemoryChannel } from "./channel.js";
import { serveDriver } from "./server.js";
import type { Driver, Logger } from "./types.js";
import { checkEventSequence } from "./validate.js";

/** A JSON-RPC error answer, as the harness throws it. */
export class RpcError extends Error {
  readonly error: ErrorObject;
  constructor(error: ErrorObject) {
    super(`${error.code}: ${error.message}`);
    this.name = "RpcError";
    this.error = error;
  }
}

/** Options for `DriverHarness.start`. */
export interface HarnessOptions {
  /** Send `driver/initialize` first. Default true. */
  initialize?: boolean;
  /** How long shutdown waits for calls in flight, in ms (see `ServeOptions`). */
  settleMs?: number;
  /** Where the driver's diagnostics go. Default: collected in `logs`. */
  log?: Logger;
}

type Waiter = { match: (e: DriverEventParams) => boolean; resolve: (e: DriverEventParams) => void };

/** A test host for one driver. */
export class DriverHarness {
  /** Every `driver/event` received, in order. */
  readonly events: DriverEventParams[] = [];
  /** Lines the driver logged. */
  readonly logs: string[] = [];
  /** Lines received that were not JSON-RPC responses or events. */
  readonly stray: string[] = [];

  private readonly host: MemoryChannel;
  private readonly served: Promise<void>;
  private nextId = 1;
  private readonly pending = new Map<
    number,
    { resolve: (v: unknown) => void; reject: (e: unknown) => void }
  >();
  private waiters: Waiter[] = [];

  private constructor(driver: Driver, options: HarnessOptions) {
    const pair = channelPair();
    this.host = pair.host;
    const log = options.log ?? ((m: string) => this.logs.push(m));
    const serve = options.settleMs === undefined ? { log } : { log, settleMs: options.settleMs };
    this.served = serveDriver(driver, pair.driver, serve);
    void this.read();
  }

  /** Starts serving `driver` and, by default, initializes it. */
  static async start(driver: Driver, options: HarnessOptions = {}): Promise<DriverHarness> {
    const harness = new DriverHarness(driver, options);
    if (options.initialize ?? true) {
      await harness.call("driver/initialize", {
        protocol: 1,
        host: { name: "agentcode-test", version: "0.0.0" },
      });
    }
    return harness;
  }

  /** Calls a driver method; rejects with `RpcError` on an error answer. */
  call<M extends DriverMethodName>(
    method: M,
    params: DriverMethods[M]["params"],
  ): Promise<DriverMethods[M]["result"]> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (v: unknown) => void, reject });
      this.host.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
    });
  }

  /** Sends a raw line, for protocol-level tests. Answers to it land in `stray`. */
  sendRaw(line: string): void {
    this.host.send(line);
  }

  /** The events of one session, in order. */
  eventsFor(sessionId: string): DriverEvent[] {
    return this.events.filter((e) => e.session_id === sessionId).map((e) => e.event);
  }

  /** The rule violations in one session's events (see `checkEventSequence`). */
  violations(sessionId: string): string[] {
    return checkEventSequence(this.eventsFor(sessionId));
  }

  /** Waits for an event matching `match` (already received ones count). */
  waitForEvent(
    match: (e: DriverEventParams) => boolean,
    timeoutMs = 2000,
  ): Promise<DriverEventParams> {
    const found = this.events.find(match);
    if (found !== undefined) return Promise.resolve(found);
    return new Promise((resolve, reject) => {
      const waiter: Waiter = { match, resolve };
      this.waiters.push(waiter);
      setTimeout(() => {
        if (this.waiters.includes(waiter)) {
          this.waiters = this.waiters.filter((w) => w !== waiter);
          reject(new Error(`no matching event within ${timeoutMs} ms`));
        }
      }, timeoutMs);
    });
  }

  /** Waits for an event of `type` in `sessionId`. */
  waitFor<T extends DriverEvent["type"]>(
    sessionId: string,
    type: T,
    timeoutMs = 2000,
  ): Promise<Extract<DriverEvent, { type: T }>> {
    return this.waitForEvent(
      (e) => e.session_id === sessionId && e.event.type === type,
      timeoutMs,
    ).then((e) => e.event as Extract<DriverEvent, { type: T }>);
  }

  /** Sends `driver/shutdown` and waits for the driver loop to end. */
  async shutdown(): Promise<void> {
    await this.call("driver/shutdown", {});
    await this.served;
  }

  /** Closes the host's side of the channel (the driver sees end of input) and waits. */
  async disconnect(): Promise<void> {
    this.host.end();
    await this.served;
  }

  private async read(): Promise<void> {
    for await (const line of this.host.lines) {
      let msg: Record<string, unknown>;
      try {
        msg = JSON.parse(line) as Record<string, unknown>;
      } catch {
        this.stray.push(line);
        continue;
      }
      if (msg.method === "driver/event") {
        const params = msg.params as DriverEventParams;
        this.events.push(params);
        const ready = this.waiters.filter((w) => w.match(params));
        this.waiters = this.waiters.filter((w) => !ready.includes(w));
        for (const w of ready) w.resolve(params);
        continue;
      }
      const pending = typeof msg.id === "number" ? this.pending.get(msg.id) : undefined;
      if (pending === undefined) {
        this.stray.push(line);
        continue;
      }
      this.pending.delete(msg.id as number);
      if (msg.error !== undefined) pending.reject(new RpcError(msg.error as ErrorObject));
      else pending.resolve(msg.result);
    }
  }
}
