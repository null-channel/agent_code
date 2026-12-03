// Typed driver errors and their JSON-RPC encoding.
//
// A driver method fails by throwing a `DriverError`. The dispatcher answers with the JSON-RPC
// error the Rust side builds with `DriverError::to_error_object` (crates/ac-protocol,
// driver/error.rs): `unsupported` (-32005) with `data.capability`, `invalid_params` (-32602),
// `not_found` (-32003), `invalid_state` (-32007), and `driver_error` (-32006) with
// `data.detail` for every other code. `data.driver` always carries the typed error.

import {
  type DriverErrorCode,
  type DriverError as DriverErrorWire,
  ERROR_CODES,
  type ErrorObject,
} from "@agentcode/protocol";

/** A driver call failed. Throw it from a driver method; the dispatcher encodes it. */
export class DriverError extends Error {
  /** What kind of failure. */
  readonly code: DriverErrorCode;
  /** For `unsupported`: the capability the driver lacks. */
  readonly capability: string | undefined;

  constructor(code: DriverErrorCode, message: string, capability?: string) {
    super(message);
    this.name = "DriverError";
    this.code = code;
    this.capability = capability;
  }

  /** The typed error as it travels in `data.driver` and in `fatal` events. */
  toWire(): DriverErrorWire {
    const wire: DriverErrorWire = { code: this.code, message: this.message };
    if (this.capability !== undefined) wire.capability = this.capability;
    return wire;
  }

  /** The JSON-RPC error object for this error. */
  toErrorObject(): ErrorObject {
    const code = rpcCodeFor(this.code);
    const error: ErrorObject = { code, message: this.message, data: { driver: this.toWire() } };
    if (error.data !== undefined) {
      if (this.capability !== undefined) error.data.capability = this.capability;
      if (code === ERROR_CODES.driver_error) error.data.detail = this.message;
    }
    return error;
  }

  /** Wraps any thrown value: a `DriverError` is kept, anything else becomes `internal`. */
  static from(err: unknown): DriverError {
    if (err instanceof DriverError) return err;
    const message = err instanceof Error ? err.message : String(err);
    return new DriverError("internal", message);
  }
}

function rpcCodeFor(code: DriverErrorCode): number {
  switch (code) {
    case "unsupported":
      return ERROR_CODES.unsupported;
    case "invalid_params":
      return ERROR_CODES.invalid_params;
    case "not_found":
      return ERROR_CODES.not_found;
    case "invalid_state":
      return ERROR_CODES.invalid_state;
    default:
      return ERROR_CODES.driver_error;
  }
}

/** `unsupported`, naming a capability (a `Capabilities` field, `permission_mode` or `config`). */
export function unsupported(capability: string): DriverError {
  return new DriverError("unsupported", `not supported: ${capability}`, capability);
}

/** `invalid_params`. */
export function invalidParams(message: string): DriverError {
  return new DriverError("invalid_params", message);
}

/** `not_found`. */
export function notFound(message: string): DriverError {
  return new DriverError("not_found", message);
}

/** `invalid_state`. */
export function invalidState(message: string): DriverError {
  return new DriverError("invalid_state", message);
}

/** `crashed`: the harness process died. */
export function crashed(message: string): DriverError {
  return new DriverError("crashed", message);
}

/**
 * A driver tried to emit an event sequence the driver protocol forbids (for example a delta for
 * an item that is not in progress, or a final status in an update). This is a bug in the driver,
 * so the session helper throws instead of sending the event.
 */
export class SequenceError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "SequenceError";
  }
}
