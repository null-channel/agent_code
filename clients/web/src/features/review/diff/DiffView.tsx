// One file's diff: a header (what happened, the path, a rename's old path, the counts) and
// the unified diff with old and new line numbers. Syntax highlighting loads lazily with the
// shared highlighter and only for the lines shown; very large diffs show their first lines
// with a button for the rest. Binary files and changes without text say so.

import type { FileDiff } from "@agentcode/protocol";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { Button, cx, formatCount, HIGHLIGHT_LIMIT } from "../../../common";
import { loadHighlighter, renderHast } from "../../../common/code/highlight";
import { languageOf } from "./language";
import { type DiffLine, parseUnified } from "./parse";

/** Lines shown before "Show the rest". */
export const DIFF_LINE_LIMIT = 400;

const CHANGE_LABELS: Readonly<Record<string, string>> = {
  added: "Added",
  modified: "Modified",
  deleted: "Deleted",
  renamed: "Renamed",
};

/** A label for a file change; an unknown one is shown neutrally as it is. */
export function changeLabel(change: string): string {
  return CHANGE_LABELS[change] ?? (change === "" ? "Changed" : change);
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
        CHANGE_COLOURS[change] ?? "text-muted",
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

function DiffTable({
  file,
  lines,
}: {
  readonly file: FileDiff;
  readonly lines: readonly DiffLine[];
}) {
  const [all, setAll] = useState(false);
  const shown = useMemo(
    () => (all || lines.length <= DIFF_LINE_LIMIT ? lines : lines.slice(0, DIFF_LINE_LIMIT)),
    [all, lines],
  );
  const highlighted = useHighlighted(shown, languageOf(file.path));
  return (
    <div className="overflow-x-auto rounded-md border border-line bg-surface">
      <table
        aria-label={`Diff of ${file.path}`}
        className="w-full border-collapse font-mono text-[12px] leading-5"
      >
        <tbody>
          {shown.map((l, i) => (
            <tr
              // biome-ignore lint/suspicious/noArrayIndexKey: lines have no identity beyond their position.
              key={i}
              data-line={l.kind}
              className={ROW[l.kind]}
            >
              <td className="w-10 border-r border-line px-1 text-right text-muted select-none">
                {l.old ?? ""}
              </td>
              <td className="w-10 border-r border-line px-1 text-right text-muted select-none">
                {l.new ?? ""}
              </td>
              <td className="w-4 px-1 text-muted select-none">{SIGN[l.kind] ?? ""}</td>
              <td className="pr-3 whitespace-pre">{highlighted?.get(i) ?? l.text}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {shown.length < lines.length ? (
        <div className="flex items-center gap-2 border-t border-line p-2 text-xs text-muted">
          <span>
            Showing {formatCount(shown.length)} of {formatCount(lines.length)} lines.
          </span>
          <Button size="sm" onClick={() => setAll(true)}>
            Show the other {formatCount(lines.length - shown.length)} lines
          </Button>
        </div>
      ) : null}
    </div>
  );
}

/** The body of one file's diff, without its header. */
export function DiffBody({ file }: { readonly file: FileDiff }) {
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
  return <DiffTable file={file} lines={lines} />;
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
