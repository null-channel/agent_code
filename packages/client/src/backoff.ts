// Reconnect backoff and idempotency keys.

/** Exponential backoff between reconnect attempts. */
export interface Backoff {
  /** The delay before the first retry, in ms. Default 250. */
  readonly initialMs: number;
  /** The longest delay, in ms. Default 30 000. */
  readonly maxMs: number;
  /** Each delay is the previous one times this. Default 2. */
  readonly multiplier: number;
  /** When true, each delay is a random value between half of it and all of it. Default true. */
  readonly jitter: boolean;
  /** Give up after this many consecutive failed attempts. Undefined retries forever. */
  readonly maxAttempts?: number;
}

export const DEFAULT_BACKOFF: Backoff = {
  initialMs: 250,
  maxMs: 30_000,
  multiplier: 2,
  jitter: true,
};

/** The delay before retry number `attempt` (1 for the first retry), in ms. */
export function backoffDelay(b: Backoff, attempt: number, random: () => number = Math.random) {
  const exp = Math.min(Math.max(attempt - 1, 0), 64);
  const full = Math.min(b.initialMs * Math.max(b.multiplier, 1) ** exp, b.maxMs);
  if (!b.jitter || full <= 0) return full;
  return full / 2 + random() * (full / 2);
}

/** True when another attempt is allowed after `failures` consecutive failures. */
export function backoffAllows(b: Backoff, failures: number): boolean {
  return b.maxAttempts === undefined || failures < b.maxAttempts;
}

/**
 * A new idempotency key: 128 random bits as hex. Uses `crypto.getRandomValues`, which,
 * unlike `crypto.randomUUID`, also works on pages served over plain HTTP.
 */
export function newIdempotencyKey(): string {
  const bytes = new Uint8Array(16);
  globalThis.crypto.getRandomValues(bytes);
  let out = "idk_";
  for (const b of bytes) out += b.toString(16).padStart(2, "0");
  return out;
}
