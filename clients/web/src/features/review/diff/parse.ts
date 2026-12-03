// Parses a unified diff into display lines with old and new line numbers. The text comes
// from the server (and, through the agent, from untrusted sources): the parser never throws,
// and anything it does not understand becomes a plain `meta` line.

/** What a display line is. */
export type DiffLineKind = "context" | "add" | "del" | "hunk" | "meta" | "note";

export interface DiffLine {
  readonly kind: DiffLineKind;
  /** The line's text without its `+`, `-` or space prefix (the whole line for hunk and meta). */
  readonly text: string;
  /** Line number on the old side (context and removed lines). */
  readonly old?: number;
  /** Line number on the new side (context and added lines). */
  readonly new?: number;
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$/;

/** File headers that the viewer shows elsewhere (path, rename, mode) and leaves out. */
const HEADER =
  /^(diff --git |index |--- |\+\+\+ |similarity index |dissimilarity index |rename from |rename to |new file mode |deleted file mode )/;

/** Parses `unified` into display lines. */
export function parseUnified(unified: string): DiffLine[] {
  const raw = unified.split("\n");
  if (raw.length > 0 && raw[raw.length - 1] === "") raw.pop();
  const out: DiffLine[] = [];
  let oldNo = 0;
  let newNo = 0;
  let oldLeft = 0;
  let newLeft = 0;
  let inHunk = false;

  for (const line of raw) {
    const text = line.endsWith("\r") ? line.slice(0, -1) : line;
    if (inHunk && (oldLeft > 0 || newLeft > 0)) {
      const c = text[0];
      if (c === " " || (c === undefined && oldLeft > 0 && newLeft > 0)) {
        out.push({ kind: "context", text: text.slice(1), old: oldNo++, new: newNo++ });
        oldLeft--;
        newLeft--;
        continue;
      }
      if (c === "-" && oldLeft > 0) {
        out.push({ kind: "del", text: text.slice(1), old: oldNo++ });
        oldLeft--;
        continue;
      }
      if (c === "+" && newLeft > 0) {
        out.push({ kind: "add", text: text.slice(1), new: newNo++ });
        newLeft--;
        continue;
      }
      if (c === "\\") {
        out.push({ kind: "note", text: text.slice(1).trim() });
        continue;
      }
      // The counts did not match the body: stop trusting them.
      inHunk = false;
    }
    if (text.startsWith("\\")) {
      out.push({ kind: "note", text: text.slice(1).trim() });
      continue;
    }
    const m = HUNK.exec(text);
    if (m !== null) {
      oldNo = Number(m[1]);
      newNo = Number(m[3]);
      oldLeft = m[2] === undefined ? 1 : Number(m[2]);
      newLeft = m[4] === undefined ? 1 : Number(m[4]);
      inHunk = true;
      out.push({ kind: "hunk", text });
      continue;
    }
    if (HEADER.test(text)) continue;
    out.push({ kind: "meta", text });
  }
  return out;
}

/** Counts added and removed lines in parsed lines. */
export function countLines(lines: readonly DiffLine[]): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const l of lines) {
    if (l.kind === "add") added++;
    else if (l.kind === "del") removed++;
  }
  return { added, removed };
}
