// Keeping what a driver sends under the protocol's message size limit (MAX_MESSAGE_BYTES), and
// saying so in the text whenever that forces shortening. The dispatcher drops an event that is
// too large, so a driver fits large tool input and request text before sending it.
//
// Sizes are JSON bytes: the UTF-8 length of the JSON encoding, escapes included, because that is
// what goes on the wire.

/** The UTF-8 length of `value`'s JSON encoding. */
export function jsonBytes(value: unknown): number {
  const json = JSON.stringify(value);
  return json === undefined ? 0 : Buffer.byteLength(json, "utf8");
}

/** The marker that stands for the part of a text left out. */
export function omittedMarker(omitted: number): string {
  return `\n[... ${omitted} characters not shown: too large for one protocol message ...]\n`;
}

/** A text shortened to fit, and whether it was. */
export interface FittedText {
  text: string;
  /** True when part of the text was left out (a marker says where and how much). */
  shortened: boolean;
}

/**
 * `text`, or its head and tail with a marker between them saying how many characters are left
 * out, so that its JSON encoding is at most `maxBytes` (and never under about 256 bytes).
 */
export function shortenText(text: string, maxBytes: number): FittedText {
  if (jsonBytes(text) <= maxBytes) return { text, shortened: false };
  const target = Math.max(maxBytes, 256);
  let keep = Math.floor(text.length * (target / jsonBytes(text)));
  for (;;) {
    keep = Math.max(0, keep);
    const half = Math.floor(keep / 2);
    const head = cutAt(text, half);
    const tailStart = cutAt(text, text.length - half);
    const out = `${text.slice(0, head)}${omittedMarker(tailStart - head)}${text.slice(tailStart)}`;
    if (jsonBytes(out) <= target || keep === 0) return { text: out, shortened: true };
    keep = Math.floor(keep * 0.8) - 1;
  }
}

/** The nearest index at or before `i` that does not split a surrogate pair. */
function cutAt(text: string, i: number): number {
  const at = Math.min(Math.max(i, 0), text.length);
  const code = text.charCodeAt(at - 1);
  return code >= 0xd800 && code <= 0xdbff ? at - 1 : at;
}

/**
 * `value` with its longest strings shortened (head and tail kept, a marker in between) until its
 * JSON encoding is at most `maxBytes`. The structure stays; only string values change. Returns
 * whether anything was shortened.
 */
export function fitJson<T>(value: T, maxBytes: number): { value: T; shortened: boolean } {
  if (jsonBytes(value) <= maxBytes) return { value, shortened: false };
  let current: unknown = structuredClone(value);
  let shortened = false;
  for (let round = 0; round < 64 && jsonBytes(current) > maxBytes; round++) {
    const longest = longestString(current);
    if (longest === undefined || longest.length <= 512) break;
    const excess = jsonBytes(current) - maxBytes;
    const cap = Math.max(256, Math.min(jsonBytes(longest) - excess, jsonBytes(longest) / 2));
    const fitted = shortenText(longest, cap).text;
    current = replaceString(current, longest, fitted);
    shortened = true;
  }
  return { value: current as T, shortened };
}

function longestString(value: unknown): string | undefined {
  let best: string | undefined;
  const visit = (v: unknown): void => {
    if (typeof v === "string") {
      if (best === undefined || v.length > best.length) best = v;
    } else if (Array.isArray(v)) {
      for (const x of v) visit(x);
    } else if (typeof v === "object" && v !== null) {
      for (const x of Object.values(v)) visit(x);
    }
  };
  visit(value);
  return best;
}

function replaceString(value: unknown, from: string, to: string): unknown {
  if (typeof value === "string") return value === from ? to : value;
  if (Array.isArray(value)) return value.map((x) => replaceString(x, from, to));
  if (typeof value === "object" && value !== null) {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value)) out[k] = replaceString(v, from, to);
    return out;
  }
  return value;
}
