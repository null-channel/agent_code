// Structural sharing: keep the old object wherever the new one has the same content, so
// views change identity only when their content changes.

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (value === null || typeof value !== "object") return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

/**
 * Returns `next`, except that every part of it deeply equal to the matching part of `prev`
 * is replaced by that part of `prev`. When the whole of `next` equals `prev`, returns
 * `prev` itself. Neither argument is changed. Works on JSON-like data (plain objects,
 * arrays and primitives); other objects are compared by identity.
 */
export function share<T>(prev: T, next: T): T {
  if (Object.is(prev, next)) return prev;
  if (Array.isArray(prev) && Array.isArray(next)) {
    let same = prev.length === next.length;
    const out = next.map((value, i) => {
      const shared = i < prev.length ? share(prev[i], value) : value;
      if (shared !== prev[i]) same = false;
      return shared;
    });
    return (same ? prev : out) as T;
  }
  if (isPlainObject(prev) && isPlainObject(next)) {
    const prevKeys = Object.keys(prev);
    const nextKeys = Object.keys(next);
    let same = prevKeys.length === nextKeys.length;
    const out: Record<string, unknown> = {};
    for (const key of nextKeys) {
      const has = Object.hasOwn(prev, key);
      const shared = has ? share(prev[key], next[key]) : next[key];
      if (!has || shared !== prev[key]) same = false;
      out[key] = shared;
    }
    return (same ? prev : out) as T;
  }
  return next;
}

/** Deep equality of JSON-like data, by the same rules as `share`. */
export function deepEqual(a: unknown, b: unknown): boolean {
  return share(a, b) === a;
}

/** Returns `prev` when both arrays hold the same elements (by identity), else `next`. */
export function sameElements<T>(prev: readonly T[], next: readonly T[]): readonly T[] {
  if (prev.length !== next.length) return next;
  for (let i = 0; i < prev.length; i++) {
    if (prev[i] !== next[i]) return next;
  }
  return prev;
}
