// Characters that make text look different from what it is, found and named so that anything
// a person is asked to approve can show them: control characters (ESC, CR, NUL, ...),
// bidirectional controls that reorder what is drawn (RLO, LRI, ...), zero-width and other
// invisible characters, and long runs of spaces that push the rest of a line out of sight.
// Newlines and tabs are kept: they are shown as what they are.

/** One character (or run of spaces) that is shown as a marker instead of as itself. */
export interface HiddenMark {
  /** The characters as they are in the text. */
  readonly raw: string;
  /** What the marker shows: a short name (`RLO`, `ZWSP`, `ESC`) or `U+XXXX`. */
  readonly label: string;
  /** A longer description, for a tooltip and screen readers. */
  readonly title: string;
}

/** Text cut into plain pieces and markers, in order. */
export type RevealedPiece = string | HiddenMark;

/** Runs of at least this many spaces are shown as one marker saying how many. */
export const SPACE_RUN = 12;

const NAMES: ReadonlyMap<number, readonly [string, string]> = new Map<
  number,
  readonly [string, string]
>([
  [0x00, ["NUL", "null character"]],
  [0x07, ["BEL", "bell"]],
  [0x08, ["BS", "backspace"]],
  [0x0b, ["VT", "vertical tab"]],
  [0x0c, ["FF", "form feed"]],
  [0x0d, ["CR", "carriage return"]],
  [0x1b, ["ESC", "escape (starts terminal control sequences)"]],
  [0x7f, ["DEL", "delete"]],
  [0x9b, ["CSI", "control sequence introducer"]],
  [0xad, ["SHY", "soft hyphen (invisible)"]],
  [0x034f, ["CGJ", "combining grapheme joiner (invisible)"]],
  [0x061c, ["ALM", "Arabic letter mark (bidirectional control)"]],
  [0x180e, ["MVS", "Mongolian vowel separator (invisible)"]],
  [0x200b, ["ZWSP", "zero-width space"]],
  [0x200c, ["ZWNJ", "zero-width non-joiner"]],
  [0x200d, ["ZWJ", "zero-width joiner"]],
  [0x200e, ["LRM", "left-to-right mark (bidirectional control)"]],
  [0x200f, ["RLM", "right-to-left mark (bidirectional control)"]],
  [0x2028, ["LS", "line separator"]],
  [0x2029, ["PS", "paragraph separator"]],
  [0x202a, ["LRE", "left-to-right embedding (bidirectional control)"]],
  [0x202b, ["RLE", "right-to-left embedding (bidirectional control)"]],
  [0x202c, ["PDF", "pop directional formatting (bidirectional control)"]],
  [0x202d, ["LRO", "left-to-right override (bidirectional control)"]],
  [0x202e, ["RLO", "right-to-left override (bidirectional control)"]],
  [0x2060, ["WJ", "word joiner (invisible)"]],
  [0x2066, ["LRI", "left-to-right isolate (bidirectional control)"]],
  [0x2067, ["RLI", "right-to-left isolate (bidirectional control)"]],
  [0x2068, ["FSI", "first strong isolate (bidirectional control)"]],
  [0x2069, ["PDI", "pop directional isolate (bidirectional control)"]],
  [0x2800, ["BLANK", "braille pattern blank (looks like a space)"]],
  [0x3164, ["HF", "Hangul filler (invisible)"]],
  [0xfeff, ["BOM", "zero-width no-break space"]],
]);

// Control (Cc) and format (Cf) characters, line and paragraph separators, every character
// Unicode says is ignored when drawn (zero-width, variation selectors, tags, fillers), the
// braille blank, and runs of spaces.
const HIDDEN = new RegExp(
  `[\\p{Cc}\\p{Cf}\\p{Zl}\\p{Zp}\\p{Default_Ignorable_Code_Point}\\u2800]| {${SPACE_RUN},}`,
  "gu",
);

function hex(code: number): string {
  return `U+${code.toString(16).toUpperCase().padStart(4, "0")}`;
}

function markOf(raw: string): HiddenMark | null {
  if (raw.length >= SPACE_RUN && raw[0] === " ") {
    return { raw, label: `${raw.length} spaces`, title: `${raw.length} spaces in a row` };
  }
  const code = raw.codePointAt(0) ?? 0;
  if (code === 0x0a || code === 0x09) return null;
  const known = NAMES.get(code);
  if (known !== undefined) return { raw, label: known[0], title: `${hex(code)}: ${known[1]}` };
  let what = "invisible or formatting character";
  if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) what = "control character";
  else if (code >= 0xe0000 && code <= 0xe007f) what = "tag character (invisible)";
  else if ((code >= 0xfe00 && code <= 0xfe0f) || (code >= 0xe0100 && code <= 0xe01ef)) {
    what = "variation selector (invisible)";
  }
  return { raw, label: hex(code), title: `${hex(code)}: ${what}` };
}

/** `text` cut into plain pieces and markers for every hidden character in it. */
export function revealPieces(text: string): RevealedPiece[] {
  const out: RevealedPiece[] = [];
  let last = 0;
  for (const m of text.matchAll(HIDDEN)) {
    const mark = markOf(m[0]);
    if (mark === null) continue;
    const at = m.index ?? 0;
    if (at > last) out.push(text.slice(last, at));
    out.push(mark);
    last = at + m[0].length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

/** How many markers `text` would show. */
export function countHidden(text: string): number {
  let n = 0;
  for (const m of text.matchAll(HIDDEN)) if (markOf(m[0]) !== null) n += 1;
  return n;
}

/**
 * `text` on one line with every hidden character written as `⟨NAME⟩` and newlines as `⏎`:
 * for places that take a plain string (a tooltip, a document title).
 */
export function revealPlain(text: string): string {
  return revealPieces(text)
    .map((p) =>
      typeof p === "string" ? p.replace(/\n/g, "⏎").replace(/\t/g, "⇥") : `⟨${p.label}⟩`,
    )
    .join("");
}
