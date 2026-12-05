// The Vim keys of the Changes tab's files (docs/keyboard.md 3.7): opening and closing diffs
// (`za` `zo` `zc` `zR` `zM`), the next and previous change (`]c` `[c`, into the next file's
// diff when one runs out), the next and previous file (`]f` `[f`), and scrolling a diff
// sideways (`zh` `zl`). Rows are the files' header buttons and each change's first line.

import type { FileDiff } from "@agentcode/protocol";
import { type RefObject, useLayoutEffect, useRef } from "react";
import { type KeyContext, useKeys } from "../../../common/hooks/keys";
import { shownChanges } from "../diff/changes";
import { CHANGE_ROW } from "../diff/DiffView";
import { CHANGES_KEYS } from "../keys";
import { focusSoon } from "../shared/requests";

/** On a file's header button: the file's path. */
export const FILE_ROW = "data-file-row";

/** How far `zh` and `zl` scroll, in pixels. */
const SIDEWAYS = 64;

interface Place {
  /** The file's index in the list. */
  readonly file: number;
  /** The change's number in the file, or -1 on the file's own row. */
  readonly change: number;
}

function focusNow(el: HTMLElement): void {
  el.focus({ preventScroll: true });
  if (typeof el.scrollIntoView === "function") el.scrollIntoView({ block: "nearest" });
}

export function useFileKeys(
  root: RefObject<HTMLElement | null>,
  files: readonly FileDiff[],
  open: ReadonlySet<string>,
  setOpen: (next: ReadonlySet<string>) => void,
): void {
  // A diff opened by `]c` or `[c`: the cursor goes to its first or last change once drawn.
  const pending = useRef<{ path: string; last: boolean } | null>(null);

  const fileRows = (): HTMLElement[] =>
    Array.from(root.current?.querySelectorAll<HTMLElement>(`[${FILE_ROW}]`) ?? []);
  const changeRows = (file: number): HTMLElement[] => {
    const item = fileRows()[file]?.closest("li");
    return Array.from(item?.querySelectorAll<HTMLElement>(`[${CHANGE_ROW}]`) ?? []);
  };
  const changeNumber = (row: HTMLElement) => Number(row.getAttribute(CHANGE_ROW));

  useLayoutEffect(() => {
    const p = pending.current;
    if (p === null || !open.has(p.path)) return;
    const at = files.findIndex((f) => f.path === p.path);
    const rows = changeRows(at);
    if (rows.length === 0) return;
    pending.current = null;
    const target = p.last ? rows[rows.length - 1] : rows[0];
    focusSoon(() => target);
  });

  const placeOf = (el: HTMLElement | null): Place | null => {
    if (el === null || root.current?.contains(el) !== true) return null;
    const header = el.hasAttribute(FILE_ROW)
      ? el
      : el.closest("li")?.querySelector<HTMLElement>(`[${FILE_ROW}]`);
    if (header == null) return null;
    const file = fileRows().indexOf(header);
    if (file < 0) return null;
    return { file, change: el.hasAttribute(CHANGE_ROW) ? changeNumber(el) : -1 };
  };

  const openFile = (path: string, on: boolean) => {
    const next = new Set(open);
    if (on) next.add(path);
    else next.delete(path);
    setOpen(next);
  };

  /** One step of `]c` (dir 1) or `[c` (dir -1) from `from`; null when there is none. */
  const step = (from: Place | null, dir: 1 | -1): HTMLElement | "opened" | null => {
    let file = from?.file ?? (dir > 0 ? 0 : files.length - 1);
    let after = from?.change ?? (dir > 0 ? -1 : Number.POSITIVE_INFINITY);
    // A file's changes come after its row: `[c` from the row starts at the file before.
    if (from !== null && from.change < 0 && dir < 0) {
      file -= 1;
      after = Number.POSITIVE_INFINITY;
    }
    for (; file >= 0 && file < files.length; file += dir) {
      const f = files[file] as FileDiff;
      if (open.has(f.path)) {
        const rows = changeRows(file).filter((r) =>
          dir > 0 ? changeNumber(r) > after : changeNumber(r) < after,
        );
        const hit = dir > 0 ? rows[0] : rows[rows.length - 1];
        if (hit !== undefined) return hit;
      } else if (shownChanges(f) > 0) {
        pending.current = { path: f.path, last: dir < 0 };
        openFile(f.path, true);
        return "opened";
      }
      after = dir > 0 ? -1 : Number.POSITIVE_INFINITY;
    }
    return null;
  };

  const change = (dir: 1 | -1) => (ctx: KeyContext) => {
    let at = placeOf(ctx.row);
    for (let i = 0; i < (ctx.count ?? 1); i++) {
      const next = step(at, dir);
      if (next === "opened") return;
      if (next === null) {
        if (i === 0) ctx.say(dir > 0 ? "No more changes" : "No earlier changes");
        return;
      }
      focusNow(next);
      at = placeOf(next);
    }
  };

  const file = (dir: 1 | -1) => (ctx: KeyContext) => {
    const rows = fileRows();
    if (rows.length === 0) return false;
    const at = placeOf(ctx.row);
    let index: number;
    if (at === null) index = dir > 0 ? 0 : rows.length - 1;
    // From a change, `[f` goes to the change's own file first.
    else if (dir < 0 && at.change >= 0) index = at.file - ((ctx.count ?? 1) - 1);
    else index = at.file + dir * (ctx.count ?? 1);
    const target = rows[Math.max(0, Math.min(rows.length - 1, index))];
    if (target !== undefined) focusNow(target);
    return true;
  };

  /** Folding: `za` toggles, `zo` opens, `zc` closes the diff of the cursor's file. */
  const fold = (how: "toggle" | "open" | "close") => (ctx: KeyContext) => {
    const at = placeOf(ctx.row);
    const f = at !== null ? files[at.file] : undefined;
    if (at === null || f === undefined) return false;
    const isOpen = open.has(f.path);
    const on = how === "toggle" ? !isOpen : how === "open";
    if (on === isOpen) return true;
    // Closing from inside the diff: the cursor goes to the file's row first.
    if (!on && at.change >= 0) {
      const header = fileRows()[at.file];
      if (header !== undefined) focusNow(header);
    }
    openFile(f.path, on);
    return true;
  };

  const sideways = (dir: 1 | -1) => (ctx: KeyContext) => {
    const at = placeOf(ctx.row);
    if (at === null || ctx.row === null) return false;
    const box =
      ctx.row.closest<HTMLElement>("[data-diff-rows]") ??
      fileRows()[at.file]?.closest("li")?.querySelector<HTMLElement>("[data-diff-rows]");
    if (box == null) return false;
    box.scrollLeft = Math.max(0, box.scrollLeft + dir * SIDEWAYS * (ctx.count ?? 1));
    return true;
  };

  useKeys(CHANGES_KEYS, {
    keys: {
      za: fold("toggle"),
      zo: fold("open"),
      zc: fold("close"),
      zR: () => setOpen(new Set(files.map((f) => f.path))),
      zM: (ctx) => {
        const at = placeOf(ctx.row);
        if (at !== null && at.change >= 0) {
          const header = fileRows()[at.file];
          if (header !== undefined) focusNow(header);
        }
        setOpen(new Set());
      },
      "]c": change(1),
      "[c": change(-1),
      "]f": file(1),
      "[f": file(-1),
      zh: sideways(-1),
      zl: sideways(1),
    },
  });
}
