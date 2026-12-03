// The typed driver object a TypeScript driver implements. It mirrors the Rust `Driver` and
// `DriverSession` traits (crates/ac-driver-api/src/driver.rs) one method per driver protocol
// method; read that file's module documentation for the ordering rules every driver keeps.

import type {
  ConfigEffect,
  ConfigValue,
  ContentBlock,
  DriverDescriptor,
  DriverOpenParams,
  DriverOpenResult,
  DriverProbeParams,
  HostInfo,
  ProbeReport,
  Resolution,
  ResumeToken,
} from "@agentcode/protocol";
import type { SessionEmitter } from "./emitter.js";

/** A driver: one per process, serving many sessions. */
export interface Driver {
  /** Static facts: kind (as in `driver = "..."`), display name, version. */
  readonly descriptor: DriverDescriptor;

  /**
   * Called once, from `driver/initialize`, with the host's identity and the protocol version both
   * sides will speak. Optional.
   */
  initialize?(host: HostInfo, protocol: number): void | Promise<void>;

  /** Is the harness installed and signed in, which models it offers. Never throws by design. */
  probe(params: DriverProbeParams): Promise<ProbeReport>;

  /**
   * Opens (or resumes, when `params.resume` is set) a session. `events` is the session's emitter;
   * keep it for the life of the session. Events emitted before `open` returns are held back and
   * sent after `ready`; if `open` throws they are dropped and nothing is sent. Send `ready`
   * yourself with `events.ready(...)` or let the dispatcher send it from the returned result.
   */
  open(params: DriverOpenParams, events: SessionEmitter): Promise<OpenedSession>;

  /**
   * Called on `driver/shutdown` after every session was closed, before the answer is sent.
   * Optional.
   */
  shutdown?(): Promise<void>;
}

/** What `Driver.open` returns: the open result and the session's handler. */
export interface OpenedSession {
  /** Returned to the host as the `session/open` result. */
  result: DriverOpenResult;
  /** Handles every later call for the session. */
  session: DriverSessionHandler;
}

/**
 * One open session. Calls for one session never overlap: the dispatcher waits for each call to
 * finish before starting the next one for the same session. Methods return promptly; a turn's
 * work goes on in the background and ends with `turn_completed`.
 */
export interface DriverSessionHandler {
  /** Starts a turn. Emit `turn_started` (`events.startTurn`) before returning. */
  startTurn(input: ContentBlock[]): Promise<void>;
  /** Asks the running turn to stop. A no-op without a running turn. */
  interrupt(): Promise<void>;
  /** Answers an open request. Throw `not_found` when it is not open. */
  resolveRequest(requestId: string, resolution: Resolution): Promise<void>;
  /** Sets one config value; says when it takes effect. */
  setConfig(key: string, value: ConfigValue): Promise<ConfigEffect>;
  /** Ends a running turn as `interrupt` would, stops the harness. Nothing is sent afterwards. */
  close(): Promise<void>;
  /** Adds input to the running turn. Needs the `steer` capability. */
  steer?(input: ContentBlock[]): Promise<void>;
  /** Forks at a turn (the latest when absent). Needs the `fork` capability. */
  fork?(at: string | undefined): Promise<ResumeToken>;
  /** Rewinds to before a turn. Needs `rewind` other than `none`. */
  rewind?(to: string): Promise<void>;
}

/** Where the dispatcher writes diagnostics. Never stdout: that carries the protocol. */
export type Logger = (message: string) => void;
