// Errors a call or a connection can end with. Every error the client raises is a
// `ClientError`; switch on `kind`, then read the fields of that kind.

import {
  ERROR_CODES,
  type ErrorCodeName,
  type ErrorData,
  type MachineId,
} from "@agentcode/protocol";

/** What went wrong, for `ClientError.kind`. */
export type ClientErrorKind =
  /** The server answered with a JSON-RPC error: see `RpcError`. */
  | "rpc"
  /** The call was not answered in time. */
  | "timeout"
  /** The caller cancelled the call (its `AbortSignal` fired). */
  | "cancelled"
  /** The client was closed, or stopped for good, before the call was answered. */
  | "closed"
  /** The connection dropped while an internal call was in flight; it is redone on reconnect. */
  | "disconnected"
  /** The message would be larger than `MAX_MESSAGE_BYTES`. */
  | "too_large"
  /** The server sent something that is not a valid answer (wrong protocol, bad shape). */
  | "protocol"
  /** What was asked cannot be done as asked, so nothing was sent (see the message). */
  | "invalid_request";

/** Base class of every error this package raises. */
export class ClientError extends Error {
  readonly kind: ClientErrorKind;

  constructor(kind: ClientErrorKind, message: string) {
    super(message);
    this.name = "ClientError";
    this.kind = kind;
  }
}

const CODE_NAMES: ReadonlyMap<number, ErrorCodeName> = new Map(
  Object.entries(ERROR_CODES).map(([name, code]) => [code, name as ErrorCodeName]),
);

/** The name of a JSON-RPC error code (`conflict`, `not_found`, ...), or undefined for others. */
export function errorCodeName(code: number): ErrorCodeName | undefined {
  return CODE_NAMES.get(code);
}

/**
 * A JSON-RPC error from the server. Decide behaviour from `code` (or `codeName`) and
 * `data`, never from `message`.
 */
export class RpcError extends ClientError {
  /** The JSON-RPC error code. */
  readonly code: number;
  /** The code's name from `ERROR_CODES`, when it has one. */
  readonly codeName: ErrorCodeName | undefined;
  /** Structured detail (`capability`, `detail`, `field`, `id`, `required_scope`, ...). */
  readonly data: ErrorData | undefined;
  /** The method that failed. */
  readonly method: string;

  constructor(method: string, code: number, message: string, data?: ErrorData) {
    super("rpc", message);
    this.name = "RpcError";
    this.code = code;
    this.codeName = errorCodeName(code);
    this.data = data;
    this.method = method;
  }
}

/** True when `error` is an `RpcError`, and, when `code` is given, has that code. */
export function isRpcError(error: unknown, code?: ErrorCodeName | number): error is RpcError {
  if (!(error instanceof RpcError)) return false;
  if (code === undefined) return true;
  return typeof code === "number" ? error.code === code : error.codeName === code;
}

/**
 * True when `error` is the server's `unavailable` (-32008): what the call is for is on a
 * machine that is not connected. `unavailableMachine` names the machine.
 */
export function isUnavailable(error: unknown): error is RpcError {
  return isRpcError(error, "unavailable");
}

/**
 * The machine an `unavailable` error names (`data.machine_id`), or undefined when `error`
 * is not `unavailable` or names none.
 */
export function unavailableMachine(error: unknown): MachineId | undefined {
  if (!isUnavailable(error)) return undefined;
  const id = error.data?.machine_id;
  return typeof id === "string" && id.length > 0 ? (id as MachineId) : undefined;
}

/** True when `error` is a `ClientError` of the given kind. */
export function isClientError(error: unknown, kind?: ClientErrorKind): error is ClientError {
  return error instanceof ClientError && (kind === undefined || error.kind === kind);
}
