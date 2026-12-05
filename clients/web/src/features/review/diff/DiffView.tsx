// One file's diff: a header (what happened, the path, a rename's old path, the counts) and
// the unified diff with old and new line numbers. Syntax highlighting loads lazily with the
// shared highlighter and only for the lines shown; very large diffs show their first lines
// with a button for the rest. Binary files and changes without text say so.

import type { FileDiff } from "@agentcode/protocol";
import { memo, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  cx,
  formatCount,
  HIGHLIGHT_LIMIT,
  loadHighlighter,
  renderHast,
  SCROLL_FOCUS,
  useFocusRescue,
  useScrollArea,
} from "../../../common";
import { rowAttrs } from "../../../common/hooks/keys";
import { own } from "../../../common/lookup";
import { type Change, changesOf } from "./changes";
import { languageOf } from "./language";
import { DIFF_CHUNK, DIFF_LINE_LIMIT } from "./limits";
import { type DiffLine, parseUnified } from "./parse";

export { DIFF_CHUNK, DIFF_LINE_LIMIT } from "./limits";

/** On a change's row: its number in the file, from 0. */
export const CHANGE_ROW = "data-change-row";

const CHANGE_LABELS: Readonly<Record<string, string>> = {
  added: "Added",
  modified: "Modified",
  deleted: "Deleted",
  renamed: "Renamed",
};

/** A label for a file change; an unknown one is shown neutrally as it is. */
export function changeLabel(change: string): string {
  return own(CHANGE_LABELS, change) ?? (change === "" ? "Changed" : change);
}

const CHANGE_COLOURS: Readonly<Record<string, string>> = {
  added: "text-ok",
  deleted: "text-danger",
  renamed: "text-accent",
  modified: "text-warn",
};

export function ChangeBadge({ change }: { readonly change: string }) {
  return (
    <span
      data-change={change}
      className={cx(
        "inline-block min-w-16 rounded border border-line px-1.5 text-center text-xs",
        own(CHANGE_COLOURS, change) ?? "text-muted",
      )}
    >
      {changeLabel(change)}
    </span>
  );
}

export function LineCounts({
  added,
  removed,
}: {
  readonly added: number;
  readonly removed: number;
}) {
  return (
    <span className="font-mono text-xs whitespace-nowrap">
      <span className="text-ok">+{formatCount(added)}</span>{" "}
      <span className="text-danger">-{formatCount(removed)}</span>
    </span>
  );
}

/** Highlights each shown line's text once the highlighter has loaded. */
function useHighlighted(
  lines: readonly DiffLine[],
  language: string | undefined,
): Map<number, ReactNode[]> | null {
  const [out, setOut] = useState<{
    lines: readonly DiffLine[];
    map: Map<number, ReactNode[]>;
  } | null>(null);
  useEffect(() => {
    if (language === undefined) return;
    let size = 0;
    for (const l of lines) size += l.text.length;
    if (size > HIGHLIGHT_LIMIT) return;
    let live = true;
    loadHighlighter().then(
      (highlight) => {
        if (!live) return;
        const map = new Map<number, ReactNode[]>();
        lines.forEach((l, i) => {
          if (l.kind !== "context" && l.kind !== "add" && l.kind !== "del") return;
          const root = highlight(l.text, language);
          if (root !== null) map.set(i, renderHast(root));
        });
        setOut({ lines, map });
      },
      () => {
        // Highlighting is optional; the plain text stays.
      },
    );
    return () => {
      live = false;
    };
  }, [lines, language]);
  return out !== null && out.lines === lines ? out.map : null;
}

const ROW: Readonly<Record<string, string>> = {
  add: "bg-ok/10",
  del: "bg-danger/10",
  hunk: "bg-raised text-muted",
  meta: "text-muted",
  note: "text-muted italic",
  context: "",
};

const SIGN: Readonly<Record<string, string>> = { add: "+", del: "-", context: " " };

/** Where each chunk of `n` lines starts. */
function chunkStarts(n: number): number[] {
  const out: number[] = [];
  for (let i = 0; i < n; i += DIFF_CHUNK) out.push(i);
  return out;
}

/**
 * Lines `start` to `end` of a diff, as a table of their own. Memoised: adding a chunk renders
 * that chunk, not every line shown before it. Each chunk is its own table because the browser
 * lays out a table whole: adding rows to one table of a hundred thousand rows cost over a
 * second per chunk in Chrome, a table per chunk costs the same for the last chunk as for the
 * first. The number columns get one width for every chunk (`numberWidth`), so they line up.
 */
const DiffChunk = memo(function DiffChunk({
  label,
  lines,
  start,
  end,
  numberWidth,
  highlighted,
  changes,
}: {
  readonly label: string;
  readonly lines: readonly DiffLine[];
  readonly start: number;
  readonly end: number;
  readonly numberWidth: string;
  readonly highlighted: Map<number, ReactNode[]> | null;
  /** The changes, by their first line, when they are rows of the file's pane: its path. */
  readonly changes: { readonly path: string; readonly at: Map<number, Change> } | null;
}) {
  const rows: ReactNode[] = [];
  const width = { width: numberWidth, minWidth: numberWidth };
  for (let i = start; i < end; i++) {
    const l = lines[i];
    if (l === undefined) break;
    const change = changes?.at.get(i);
    const row =
      change !== undefined && changes !== null
        ? {
            ...rowAttrs(`change:${changes.path}:${change.n}`, { copy: change.text }),
            [CHANGE_ROW]: String(change.n),
          }
        : null;
    rows.push(
      <tr
        key={i}
        data-line={l.kind}
        className={cx(own(ROW, l.kind), row !== null && SCROLL_FOCUS)}
        {...row}
      >
        <td style={width} className="border-r border-line px-1 text-right text-muted select-none">
          {l.old ?? ""}
        </td>
        <td style={width} className="border-r border-line px-1 text-right text-muted select-none">
          {l.new ?? ""}
        </td>
        <td className="w-4 px-1 text-muted select-none">{own(SIGN, l.kind) ?? ""}</td>
        <td className="pr-3 whitespace-pre">{highlighted?.get(i) ?? l.text}</td>
      </tr>,
    );
  }
  return (
    <table
      aria-label={label}
      className="w-full border-collapse font-mono text-[12px] leading-5"
      data-diff-chunk={start}
    >
      <tbody>{rows}</tbody>
    </table>
  );
});

/** The width of the line number columns: the widest number of the diff, and padding. */
function numberWidthOf(lines: readonly DiffLine[]): string {
  let most = 0;
  for (const l of lines) most = Math.max(most, l.old ?? 0, l.new ?? 0);
  return `calc(${Math.max(3, String(most).length)}ch + 0.5rem + 1px)`;
}

function DiffTable({
  file,
  lines,
  rows,
}: {
  readonly file: FileDiff;
  readonly lines: readonly DiffLine[];
  readonly rows: boolean;
}) {
  const [all, setAll] = useState(false);
  const [limit, setLimit] = useState(DIFF_LINE_LIMIT);
  // Shown in full: the rest is added a chunk at a time, each after the page has drawn the
  // last, so a diff of a hundred thousand lines never blocks the page for long.
  useEffect(() => {
    if (!all || limit >= lines.length) return;
    const timer = setTimeout(() => setLimit((l) => l + DIFF_CHUNK), 0);
    return () => clearTimeout(timer);
  }, [all, limit, lines.length]);
  const shown = useMemo(
    () => (lines.length <= limit ? lines : lines.slice(0, limit)),
    [limit, lines],
  );
  const growing = all && shown.length < lines.length;
  // Once the whole diff is asked for, it is highlighted once, whole: highlighting what is
  // shown would highlight every line again (and re-render every chunk) at each chunk.
  const highlighted = useHighlighted(all ? lines : shown, languageOf(file.path));
  const numberWidth = useMemo(() => numberWidthOf(lines), [lines]);
  const changes = useMemo(
    () => (rows ? { path: file.path, at: changesOf(lines) } : null),
    [rows, file.path, lines],
  );
  // Scrolled sideways from the keyboard while the lines are wider than the box. "Show the
  // other N lines" goes once pressed: the focus stays on this diff, not on the page.
  const box = useRef<HTMLDivElement | null>(null);
  const scrollArea = useScrollArea(box, `Diff of ${file.path}`, true);
  const rescue = useFocusRescue<HTMLDivElement>(() => box.current?.focus());
  const boxRef = useCallback(
    (el: HTMLDivElement | null) => {
      box.current = el;
      rescue(el);
    },
    [rescue],
  );
  return (
    <div
      ref={boxRef}
      className={cx("overflow-x-auto rounded-md border border-line bg-surface", SCROLL_FOCUS)}
      data-diff-rows=""
      {...scrollArea}
    >
      {chunkStarts(shown.length).map((start) => {
        const end = Math.min(shown.length, start + DIFF_CHUNK);
        return (
          <DiffChunk
            key={start}
            label={
              start === 0
                ? `Diff of ${file.path}`
                : `Diff of ${file.path}, lines ${formatCount(start + 1)} to ${formatCount(end)}`
            }
            lines={lines}
            start={start}
            end={end}
            numberWidth={numberWidth}
            highlighted={highlighted}
            changes={changes}
          />
        );
      })}
      {shown.length < lines.length ? (
        <div className="flex items-center gap-2 border-t border-line p-2 text-xs text-muted">
          <span role={growing ? "status" : undefined}>
            Showing {formatCount(shown.length)} of {formatCount(lines.length)} lines
            {growing ? "…" : "."}
          </span>
          {growing ? null : (
            <Button size="sm" onClick={() => setAll(true)}>
              Show the other {formatCount(lines.length - shown.length)} lines
            </Button>
          )}
        </div>
      ) : null}
    </div>
  );
}

/**
 * The body of one file's diff, without its header. With `rows`, each change's first line is a
 * row of the pane around it (`]c` and `[c` move between them).
 */
export function DiffBody({
  file,
  rows = false,
}: {
  readonly file: FileDiff;
  readonly rows?: boolean;
}) {
  const lines = useMemo(() => (file.binary ? [] : parseUnified(file.unified)), [file]);
  if (file.binary) {
    return (
      <p className="text-sm text-muted">
        Binary file
        {file.change === "deleted" ? " deleted" : file.change === "added" ? " added" : ""}: there is
        no text diff to show.
      </p>
    );
  }
  if (lines.length === 0) {
    if (file.change === "renamed") {
      return <p className="text-sm text-muted">Moved without changes to its content.</p>;
    }
    if (file.change === "deleted")
      return <p className="text-sm text-muted">The file was deleted.</p>;
    return <p className="text-sm text-muted">No changes to the text.</p>;
  }
  return <DiffTable file={file} lines={lines} rows={rows} />;
}

/** The header line for one file: change, path (with a rename's old path) and counts. */
export function FileHeader({ file }: { readonly file: FileDiff }) {
  return (
    <span className="flex min-w-0 flex-1 flex-wrap items-center gap-2 text-left">
      <ChangeBadge change={file.change} />
      <span className="min-w-0 truncate font-mono text-sm">
        {file.old_path !== undefined && file.old_path !== file.path ? (
          <>
            <span className="text-muted">{file.old_path}</span> → {file.path}
          </>
        ) : (
          file.path
        )}
      </span>
      {file.binary ? (
        <span className="text-xs text-muted">binary</span>
      ) : (
        <LineCounts added={file.added} removed={file.removed} />
      )}
    </span>
  );
}

/** One file's diff with its header. */
export function DiffView({ file }: { readonly file: FileDiff }) {
  return (
    <section aria-label={file.path} className="flex flex-col gap-2">
      <FileHeader file={file} />
      <DiffBody file={file} />
    </section>
  );
}
