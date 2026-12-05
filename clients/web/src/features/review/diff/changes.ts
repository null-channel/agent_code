// The changes of a diff, as Vim's diff mode has them: each run of added and removed lines is
// one change, which `]c` and `[c` move between. The first line of each is a row the key
// engine's cursor can be on.

import { DIFF_LINE_LIMIT } from "./limits";
import { type DiffLine, parseUnified } from "./parse";

/** One change: where it starts in the lines, its number in the file, and its text. */
export interface Change {
  readonly start: number;
  readonly n: number;
  /** Its lines with their signs, for `yy`. */
  readonly text: string;
}

const CHANGED = new Set(["add", "del"]);

/** The changes in `lines`, by the index of their first line. */
export function changesOf(lines: readonly DiffLine[]): Map<number, Change> {
  const out = new Map<number, Change>();
  let i = 0;
  while (i < lines.length) {
    const line = lines[i] as DiffLine;
    if (!CHANGED.has(line.kind)) {
      i += 1;
      continue;
    }
    const start = i;
    const text: string[] = [];
    // "\ No newline at end of file" belongs to the change it follows.
    while (i < lines.length && (CHANGED.has(lines[i]?.kind ?? "") || lines[i]?.kind === "note")) {
      const l = lines[i] as DiffLine;
      text.push(l.kind === "add" ? `+${l.text}` : l.kind === "del" ? `-${l.text}` : l.text);
      i += 1;
    }
    out.set(start, { start, n: out.size, text: text.join("\n") });
  }
  return out;
}

/** How many changes a file's diff shows before "Show the rest": 0 for none (binary, a move). */
export function shownChanges(file: { readonly binary: boolean; readonly unified: string }): number {
  if (file.binary) return 0;
  let n = 0;
  for (const c of changesOf(parseUnified(file.unified)).values()) {
    if (c.start < DIFF_LINE_LIMIT) n += 1;
  }
  return n;
}
