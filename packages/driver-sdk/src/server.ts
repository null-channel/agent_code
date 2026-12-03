// The stdio driver protocol loop (agents.md section 6): reads JSON-RPC requests line by line,
// dispatches them to the typed driver, answers, and sends `driver/event` notifications.
//
// Calls for one session run one at a time, in arrival order; calls for different sessions and
// `driver/probe` run concurrently. Events a method emits are written before its answer.

import {
  DRIVER_PROTOCOL_VERSION,
  type DriverEventParams,
  type DriverMethodName,
  type DriverMethods,
  ERROR_CODES,
  type ErrorObject,
  MAX_MESSAGE_BYTES,
  type RpcId,
} from "@agentcode/protocol";
import type { LineChannel } from "./channel.js";
import { SessionEmitter } from "./emitter.js";
import { DriverError, invalidParams, invalidState, notFound, unsupported } from "./errors.js";
import type { Driver, DriverSessionHandler, Logger } from "./types.js";

/** Options for `serveDriver`. */
export interface ServeOptions {
  /** Diagnostics. Default: one line on stderr. */
  log?: Logger;
  /** How long shutdown and end of input wait for calls in flight, in ms. Default 5000. */
  settleMs?: number;
}

interface SessionEntry {
  handler: DriverSessionHandler;
  emitter: SessionEmitter;
  queue: Promise<unknown>;
}

class RpcFailure extends Error {
  readonly error: ErrorObject;
  constructor(error: ErrorObject) {
    super(error.message);
    this.error = error;
  }
}

/** How long shutdown and end of input wait for calls still in flight. */
const SETTLE_MS = 5000;

const SESSION_METHODS = new Set<string>([
  "turn/start",
  "turn/steer",
  "turn/interrupt",
  "request/resolve",
  "session/set_config",
  "session/fork",
  "session/rewind",
  "session/close",
]);

/**
 * Serves `driver` on `channel` until the host sends `driver/shutdown` or closes the channel.
 * Every open session is closed before this resolves.
 */
export async function serveDriver(
  driver: Driver,
  channel: LineChannel,
  options: ServeOptions = {},
): Promise<void> {
  const server = new DriverServer(
    driver,
    channel,
    options.log ?? defaultLog,
    options.settleMs ?? SETTLE_MS,
  );
  await server.run();
}

function defaultLog(message: string): void {
  process.stderr.write(`${message}\n`);
}

class DriverServer {
  private readonly sessions = new Map<string, SessionEntry>();
  private readonly opening = new Set<string>();
  /** `session/open` calls in progress: closing waits for them and closes what they opened. */
  private readonly openingCalls = new Set<Promise<unknown>>();
  /** Set once every session is being closed: a session opened after this is closed at once. */
  private closed = false;
  private initialized = false;
  /** The `driver/initialize` call in progress, if any: later calls wait for it. */
  private initializing: Promise<unknown> | undefined;
  private stopping = false;
  private finish: (() => void) | undefined;
  private readonly inflight = new Map<object, Promise<void>>();

  constructor(
    private readonly driver: Driver,
    private readonly channel: LineChannel,
    private readonly log: Logger,
    private readonly settleMs: number,
  ) {}

  async run(): Promise<void> {
    const stopped = new Promise<void>((resolve) => {
      this.finish = resolve;
    });
    const reading = (async () => {
      for await (const line of this.channel.lines) {
        if (this.stopping) break;
        const token = {};
        const handled = this.handleLine(line, token);
        this.inflight.set(token, handled);
        void handled.finally(() => this.inflight.delete(token));
      }
    })();
    await Promise.race([stopped, reading]);
    if (this.stopping) {
      // Input may end while `driver/shutdown` is still being handled: wait for its answer.
      await stopped;
    } else {
      // End of input without `driver/shutdown`: the same cleanup a shutdown does.
      await this.settle(undefined);
      await this.closeAll();
      await this.shutdownDriver();
    }
    await this.channel.flush();
  }

  /** Waits (up to a few seconds) for the calls in flight, except `except`, to be answered. */
  private async settle(except: object | undefined): Promise<void> {
    const others = [...this.inflight].filter(([t]) => t !== except).map(([, p]) => p);
    if (others.length === 0) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const limit = new Promise<void>((resolve) => {
      timer = setTimeout(resolve, this.settleMs);
    });
    await Promise.race([Promise.allSettled(others), limit]);
    clearTimeout(timer);
  }

  private async handleLine(line: string, token: object): Promise<void> {
    if (line.trim() === "") return;
    if (Buffer.byteLength(line, "utf8") > MAX_MESSAGE_BYTES) {
      this.respondError(null, rpcError(ERROR_CODES.invalid_request, "message too large"));
      return;
    }
    let message: unknown;
    try {
      message = JSON.parse(line);
    } catch {
      this.respondError(null, rpcError(ERROR_CODES.parse_error, "invalid JSON"));
      return;
    }
    if (typeof message !== "object" || message === null || Array.isArray(message)) {
      this.respondError(null, rpcError(ERROR_CODES.invalid_request, "not a JSON-RPC message"));
      return;
    }
    const msg = message as Record<string, unknown>;
    const method = msg.method;
    const id = msg.id;
    if (typeof method !== "string") return; // a response: the driver sends no requests
    if (id === undefined || id === null) {
      this.log(`ignoring notification ${method}`);
      return;
    }
    if (typeof id !== "string" && typeof id !== "number") {
      this.respondError(null, rpcError(ERROR_CODES.invalid_request, "invalid id"));
      return;
    }
    const params = (msg.params ?? {}) as Record<string, unknown>;
    try {
      const result = await this.dispatch(method, params, token);
      this.write({ jsonrpc: "2.0", id, result });
    } catch (err) {
      this.respondError(id, toErrorObject(err));
    } finally {
      if (method === "driver/shutdown" && this.stopping) this.finish?.();
    }
  }

  private async dispatch(
    method: string,
    params: Record<string, unknown>,
    token: object,
  ): Promise<unknown> {
    if (method === "driver/initialize") {
      const running = this.initialize(params);
      this.initializing = running;
      try {
        return await running;
      } finally {
        if (this.initializing === running) this.initializing = undefined;
      }
    }
    if (!isDriverMethod(method)) {
      throw new RpcFailure(rpcError(ERROR_CODES.method_not_found, `unknown method ${method}`));
    }
    // A host may send the next call before `driver/initialize` is answered.
    if (!this.initialized && this.initializing !== undefined) {
      await this.initializing.catch(() => undefined);
    }
    if (!this.initialized && method !== "driver/shutdown")
      throw invalidState("`driver/initialize` must be the first call");
    if (method === "driver/probe") {
      return this.driver.probe(params as unknown as DriverMethods["driver/probe"]["params"]);
    }
    if (method === "session/open") return this.trackOpen(this.open(params));
    if (method === "driver/shutdown") return this.shutdown(token);
    if (SESSION_METHODS.has(method)) return this.sessionCall(method, params);
    throw new RpcFailure(rpcError(ERROR_CODES.method_not_found, `unknown method ${method}`));
  }

  private async initialize(params: Record<string, unknown>): Promise<unknown> {
    const p = params as unknown as DriverMethods["driver/initialize"]["params"];
    if (typeof p.protocol !== "number") throw invalidParams("`protocol` must be a number");
    const protocol = Math.min(p.protocol, DRIVER_PROTOCOL_VERSION);
    await this.driver.initialize?.(p.host, protocol);
    this.initialized = true;
    const result: DriverMethods["driver/initialize"]["result"] = {
      protocol,
      driver: this.driver.descriptor,
    };
    return result;
  }

  private trackOpen(call: Promise<unknown>): Promise<unknown> {
    this.openingCalls.add(call);
    const done = () => this.openingCalls.delete(call);
    call.then(done, done);
    return call;
  }

  private async open(params: Record<string, unknown>): Promise<unknown> {
    const p = params as unknown as DriverMethods["session/open"]["params"];
    if (typeof p.session_id !== "string" || p.session_id === "") {
      throw invalidParams("`session_id` must be a non-empty string");
    }
    if (typeof p.cwd !== "string") throw invalidParams("`cwd` must be a string");
    const sessionId = p.session_id;
    if (this.sessions.has(sessionId) || this.opening.has(sessionId)) {
      throw invalidParams(`session ${sessionId} is already open`);
    }
    if (this.closed) throw invalidState("the driver is shutting down");
    this.opening.add(sessionId);
    const emitter = new SessionEmitter((event) => this.sendEvent(sessionId, event));
    try {
      const opened = await this.driver.open(p, emitter);
      const { result } = opened;
      if (this.closed) {
        // Shutdown (or end of input) came while this open ran: nobody will close it later.
        emitter.discard();
        try {
          await opened.session.close();
        } catch (err) {
          this.log(`closing session ${sessionId} failed: ${DriverError.from(err).message}`);
        }
        throw invalidState("the driver is shutting down");
      }
      if (!emitter.isReady) emitter.setCapabilities(result.capabilities);
      emitter.activate(() => {
        const ready: { config: typeof result.config; resumeToken?: string } = {
          config: result.config,
        };
        if (result.resume_token !== undefined) ready.resumeToken = result.resume_token;
        return ready;
      });
      this.sessions.set(sessionId, { handler: opened.session, emitter, queue: Promise.resolve() });
      return result;
    } catch (err) {
      emitter.discard();
      throw err;
    } finally {
      this.opening.delete(sessionId);
    }
  }

  private sessionCall(method: string, params: Record<string, unknown>): Promise<unknown> {
    const sessionId = params.session_id;
    if (typeof sessionId !== "string") throw invalidParams("`session_id` must be a string");
    const entry = this.sessions.get(sessionId);
    if (entry === undefined) {
      if (method === "session/close") return Promise.resolve({});
      throw notFound(`unknown session ${sessionId}`);
    }
    const run = () => this.callHandler(entry, sessionId, method, params);
    const next = entry.queue.then(run, run);
    entry.queue = next.catch(() => undefined);
    return next;
  }

  private async callHandler(
    entry: SessionEntry,
    sessionId: string,
    method: string,
    params: Record<string, unknown>,
  ): Promise<unknown> {
    const h = entry.handler;
    switch (method) {
      case "turn/start":
        await h.startTurn(requireArray(params.input, "input"));
        return {};
      case "turn/steer":
        if (h.steer === undefined) throw unsupported("steer");
        await h.steer(requireArray(params.input, "input"));
        return {};
      case "turn/interrupt":
        await h.interrupt();
        return {};
      case "request/resolve": {
        const p = params as unknown as DriverMethods["request/resolve"]["params"];
        if (typeof p.request_id !== "string") throw invalidParams("`request_id` must be a string");
        if (typeof p.resolution !== "object" || p.resolution === null) {
          throw invalidParams("`resolution` must be an object");
        }
        await h.resolveRequest(p.request_id, p.resolution);
        return {};
      }
      case "session/set_config": {
        const p = params as unknown as DriverMethods["session/set_config"]["params"];
        if (typeof p.key !== "string") throw invalidParams("`key` must be a string");
        return { effect: await h.setConfig(p.key, p.value) };
      }
      case "session/fork": {
        if (h.fork === undefined) throw unsupported("fork");
        const at = typeof params.turn_id === "string" ? params.turn_id : undefined;
        return { resume_token: await h.fork(at) };
      }
      case "session/rewind":
        if (h.rewind === undefined) throw unsupported("rewind");
        if (typeof params.turn_id !== "string") throw invalidParams("`turn_id` must be a string");
        await h.rewind(params.turn_id);
        return {};
      case "session/close":
        try {
          await h.close();
        } finally {
          entry.emitter.close();
          this.sessions.delete(sessionId);
        }
        return {};
      default:
        throw new RpcFailure(rpcError(ERROR_CODES.method_not_found, `unknown method ${method}`));
    }
  }

  private async shutdown(token: object): Promise<unknown> {
    this.stopping = true;
    await this.settle(token);
    await this.closeAll();
    await this.shutdownDriver();
    return {};
  }

  private async shutdownDriver(): Promise<void> {
    try {
      await this.driver.shutdown?.();
    } catch (err) {
      this.log(`driver shutdown failed: ${DriverError.from(err).message}`);
    }
  }

  /**
   * Closes every open session, and every session whose `session/open` is still running once
   * that call completes (it closes what it opened and answers an error).
   */
  private async closeAll(): Promise<void> {
    this.closed = true;
    const entries = [...this.sessions.entries()];
    this.sessions.clear();
    await Promise.all(
      entries.map(async ([id, entry]) => {
        try {
          await entry.queue;
          await entry.handler.close();
        } catch (err) {
          this.log(`closing session ${id} failed: ${DriverError.from(err).message}`);
        } finally {
          entry.emitter.close();
        }
      }),
    );
    await Promise.allSettled([...this.openingCalls]);
  }

  private sendEvent(sessionId: string, event: DriverEventParams["event"]): void {
    const params: DriverEventParams = { session_id: sessionId, event };
    this.write({ jsonrpc: "2.0", method: "driver/event", params }, true);
  }

  private respondError(id: RpcId | null, error: ErrorObject): void {
    this.write({ jsonrpc: "2.0", id, error });
  }

  private write(message: Record<string, unknown>, isEvent = false): void {
    let line = JSON.stringify(message);
    if (Buffer.byteLength(line, "utf8") > MAX_MESSAGE_BYTES) {
      if (isEvent) {
        this.log("dropping a driver event larger than the message size limit");
        return;
      }
      const id = (message.id ?? null) as RpcId | null;
      line = JSON.stringify({
        jsonrpc: "2.0",
        id,
        error: new DriverError(
          "internal",
          "result larger than the message size limit",
        ).toErrorObject(),
      });
    }
    this.channel.send(line);
  }
}

function isDriverMethod(method: string): method is DriverMethodName {
  return (
    method === "driver/probe" ||
    method === "session/open" ||
    method === "driver/shutdown" ||
    SESSION_METHODS.has(method)
  );
}

function requireArray<T>(value: unknown, name: string): T[] {
  if (!Array.isArray(value)) throw invalidParams(`\`${name}\` must be an array`);
  return value as T[];
}

function rpcError(code: number, message: string): ErrorObject {
  return { code, message };
}

function toErrorObject(err: unknown): ErrorObject {
  if (err instanceof RpcFailure) return err.error;
  return DriverError.from(err).toErrorObject();
}
