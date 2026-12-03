// Calls in flight: ids, correlation of responses, timeouts and cancellation. Calls outlive
// connections: one not yet answered when a connection drops is sent again on the next one
// (with the same idempotency key) unless it is marked not to be retried.

import type { ErrorObject } from "@agentcode/protocol";
import { MAX_MESSAGE_BYTES } from "@agentcode/protocol";
import { ClientError, RpcError } from "./errors.js";

/** Options of one call. */
export interface CallOptions {
  /** Give up after this many ms from the moment of the call (waiting for a reconnect counts). */
  readonly timeoutMs?: number;
  /** Cancels the call: it rejects with a `cancelled` error. The server may still act on it. */
  readonly signal?: AbortSignal;
  /**
   * The idempotency key of a mutating call. Leave it out to let the client generate one;
   * pass the key of an earlier call that timed out to retry it safely.
   */
  readonly idempotencyKey?: string;
}

interface PendingCall {
  readonly id: number;
  readonly method: string;
  readonly text: string;
  /** Sent again after a reconnect. */
  readonly retry: boolean;
  /** The connection it was last sent on; 0 when not sent on the current one. */
  sentOn: number;
  readonly resolve: (value: unknown) => void;
  readonly reject: (error: ClientError) => void;
  readonly dispose: () => void;
}

const encoder = new TextEncoder();

/** True when `text` is larger than the protocol's message limit. */
export function tooLarge(text: string): boolean {
  // Fast path: a UTF-16 string encodes to at most three bytes per code unit.
  if (text.length * 3 <= MAX_MESSAGE_BYTES) return false;
  return encoder.encode(text).length > MAX_MESSAGE_BYTES;
}

/** The calls in flight. */
export class CallTable {
  private nextId = 0;
  private readonly calls = new Map<number, PendingCall>();

  /** Takes an id from the counter without registering a call (for the handshake). */
  allocateId(): number {
    return ++this.nextId;
  }

  /** Number of calls in flight. */
  get size(): number {
    return this.calls.size;
  }

  /**
   * Registers a call and returns its id and promise. The caller sends it with `takeUnsent`.
   * Rejects at once when the message would be too large or the signal has already fired.
   */
  add(
    method: string,
    params: unknown,
    retry: boolean,
    options: CallOptions,
    defaultTimeoutMs: number,
  ): Promise<unknown> {
    const id = ++this.nextId;
    const message: Record<string, unknown> = { jsonrpc: "2.0", id, method };
    if (params !== undefined) message.params = params;
    const text = JSON.stringify(message);
    if (tooLarge(text)) {
      return Promise.reject(
        new ClientError("too_large", `the ${method} call is larger than the message limit`),
      );
    }
    const signal = options.signal;
    if (signal?.aborted) {
      return Promise.reject(new ClientError("cancelled", `${method} was cancelled`));
    }
    return new Promise((resolve, reject) => {
      const timeoutMs = options.timeoutMs ?? defaultTimeoutMs;
      const timer =
        Number.isFinite(timeoutMs) && timeoutMs > 0
          ? setTimeout(
              () =>
                this.fail(
                  id,
                  new ClientError("timeout", `${method} timed out after ${timeoutMs} ms`),
                ),
              timeoutMs,
            )
          : undefined;
      const onAbort = () => this.fail(id, new ClientError("cancelled", `${method} was cancelled`));
      signal?.addEventListener("abort", onAbort, { once: true });
      this.calls.set(id, {
        id,
        method,
        text,
        retry,
        sentOn: 0,
        resolve,
        reject,
        dispose: () => {
          if (timer !== undefined) clearTimeout(timer);
          signal?.removeEventListener("abort", onAbort);
        },
      });
    });
  }

  /** Marks every call not yet sent on `connection` as sent and returns their frames, by id. */
  takeUnsent(connection: number): string[] {
    const out: string[] = [];
    for (const call of this.calls.values()) {
      if (call.sentOn === connection) continue;
      call.sentOn = connection;
      out.push(call.text);
    }
    return out;
  }

  /** The method of a call in flight. */
  method(id: number): string | undefined {
    return this.calls.get(id)?.method;
  }

  /** Settles a call with a response. Ignores ids that are not in flight (late or unknown). */
  settle(id: unknown, result: unknown, error: ErrorObject | undefined): void {
    if (typeof id !== "number") return;
    const call = this.calls.get(id);
    if (call === undefined) return;
    this.calls.delete(id);
    call.dispose();
    if (error !== undefined) {
      call.reject(new RpcError(call.method, error.code, error.message, error.data));
    } else {
      call.resolve(result);
    }
  }

  /** Rejects one call. */
  fail(id: number, error: ClientError): void {
    const call = this.calls.get(id);
    if (call === undefined) return;
    this.calls.delete(id);
    call.dispose();
    call.reject(error);
  }

  /**
   * A connection dropped: calls to retry wait for the next one; the others are rejected
   * with a `disconnected` error.
   */
  disconnected(): void {
    for (const call of [...this.calls.values()]) {
      if (call.retry) {
        call.sentOn = 0;
      } else {
        this.fail(
          call.id,
          new ClientError("disconnected", `the connection dropped during ${call.method}`),
        );
      }
    }
  }

  /** Rejects every call. */
  failAll(error: ClientError): void {
    for (const id of [...this.calls.keys()]) this.fail(id, error);
  }
}
