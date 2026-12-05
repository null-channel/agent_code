// List behaviour for any pane marked with `data-keys-pane` and rows with `data-keys-row`
// (docs/keyboard.md 3.2): `j` `k`, `gg` `G` and counts, `<C-d>` `<C-u>`, `<C-e>` `<C-y>`,
// `zz` `zt` `zb`, Enter and `yy`. A pane that supplies a row model (a virtualised list) is
// moved through its model; the rest is read from the page. A pane without rows (a page of
// text, a dialog) is scrolled instead.

import { focusMainArea } from "../common/hooks/focus";
import type { Cursor, RowModel } from "./cursor";
import {
  KEY_ATTRS,
  leafPanes,
  mainPane,
  paneOf,
  rowId,
  rowOf,
  rowsOf,
  scrollerIn,
  scrollerOf,
} from "./dom";
import type { Say } from "./registry";

/** One line of scrolling, in pixels, for `<C-e>` `<C-y>` and `j` `k` in a pane without rows. */
const LINE = 40;
/** Rows moved by half a screen when the page has no layout to measure. */
const HALF_FALLBACK = 10;

export interface ListEnv {
  readonly cursor: Cursor;
  readonly say: Say;
}

/** Puts the cursor on `row`: the focus, scrolled into view. */
export function focusRow(env: ListEnv, row: HTMLElement): void {
  env.cursor.makeFocusable(row);
  row.focus({ preventScroll: true });
  if (typeof row.scrollIntoView === "function") row.scrollIntoView({ block: "nearest" });
}

/**
 * The pane the list keys act on for the focus on `active`: its pane, else the dialog, else
 * the main area. A pane without rows of its own that holds other panes hands on to its first.
 */
export function listPane(active: Element | null, modal: HTMLElement | null): HTMLElement | null {
  const pane = paneOf(active, modal) ?? modal ?? mainPane();
  if (pane === null) return null;
  if (rowsOf(pane).length > 0) return pane;
  const inner = leafPanes(pane).filter((p) => p !== pane);
  return inner[0] ?? pane;
}

/** Moves the cursor into `pane`: its remembered row, its first row, its first pane, or itself. */
export async function enterPane(env: ListEnv, pane: HTMLElement): Promise<void> {
  const rows = rowsOf(pane);
  const model = env.cursor.modelOf(pane);
  const remembered = env.cursor.remembered(pane);
  if (remembered !== null) return focusRow(env, remembered);
  const id = env.cursor.rememberedId(pane) ?? model?.first() ?? null;
  if (model !== null && id !== null) {
    const el = await model.reveal(id);
    if (el !== null) return focusRow(env, el);
  }
  const first = rows[0];
  if (first !== undefined) return focusRow(env, first);
  const inner = leafPanes(pane).filter((p) => p !== pane);
  if (inner[0] !== undefined) return enterPane(env, inner[0]);
  env.cursor.makeFocusable(pane);
  pane.focus({ preventScroll: true });
}

/** The cursor's row in `pane`: the focused one, else the remembered one. */
function currentRow(env: ListEnv, pane: HTMLElement, active: Element | null): HTMLElement | null {
  return rowOf(active, pane) ?? env.cursor.remembered(pane);
}

async function revealAndFocus(env: ListEnv, model: RowModel, id: string | null): Promise<boolean> {
  if (id === null) return false;
  const el = await model.reveal(id);
  if (el === null) return false;
  focusRow(env, el);
  return true;
}

function scrollBy(pane: HTMLElement, dy: number): void {
  const box = scrollerIn(pane);
  box.scrollTop = Math.max(0, box.scrollTop + dy);
}

/** `j` and `k` (n rows down, or up for a negative n). */
export function moveRows(env: ListEnv, pane: HTMLElement, active: Element | null, n: number) {
  const model = env.cursor.modelOf(pane);
  const row = currentRow(env, pane, active);
  if (model !== null) {
    // From outside the rows (the pane itself has the focus): to the remembered row first.
    const on = rowOf(active, pane);
    const from = on !== null ? rowId(on) : env.cursor.rememberedId(pane);
    void revealAndFocus(
      env,
      model,
      from === null ? model.first() : on === null ? from : model.step(from, n),
    );
    return;
  }
  const rows = rowsOf(pane);
  if (rows.length === 0) {
    scrollBy(pane, n * LINE);
    return;
  }
  // From outside the rows (the pane itself has the focus): to the remembered row first.
  if (row === null || rowOf(active, pane) === null) {
    focusRow(env, row ?? (rows[0] as HTMLElement));
    return;
  }
  const at = rows.indexOf(row);
  const next = rows[Math.max(0, Math.min(rows.length - 1, at + n))];
  if (next !== undefined) focusRow(env, next);
}

/** `gg` (first, or row `count`) and `G` (last, or row `count`). */
export function jump(env: ListEnv, pane: HTMLElement, to: "first" | "last", count: number | null) {
  const model = env.cursor.modelOf(pane);
  if (model !== null) {
    let id: string | null;
    if (count !== null) {
      const first = model.first();
      id = model.numbered?.(count) ?? (first === null ? null : model.step(first, count - 1));
    } else {
      id = to === "first" ? model.first() : model.last();
    }
    void revealAndFocus(env, model, id);
    return;
  }
  const rows = rowsOf(pane);
  if (rows.length === 0) {
    const box = scrollerIn(pane);
    box.scrollTop = to === "first" ? 0 : box.scrollHeight;
    return;
  }
  const index = count !== null ? count - 1 : to === "first" ? 0 : rows.length - 1;
  const row = rows[Math.max(0, Math.min(rows.length - 1, index))];
  if (row !== undefined) focusRow(env, row);
}

/** Whether the page has layout to measure (jsdom has none). */
function measurable(el: HTMLElement): boolean {
  return el.clientHeight > 0;
}

/** The shown row whose top is nearest `y` (a viewport coordinate) inside `box`. */
function rowNear(rows: HTMLElement[], box: HTMLElement, y: number): HTMLElement | null {
  const view = box.getBoundingClientRect();
  let best: HTMLElement | null = null;
  let bestDistance = Number.POSITIVE_INFINITY;
  for (const row of rows) {
    const r = row.getBoundingClientRect();
    if (r.bottom <= view.top || r.top >= view.bottom) continue;
    const d = Math.abs(r.top - y);
    if (d < bestDistance) {
      best = row;
      bestDistance = d;
    }
  }
  return best;
}

function nextFrame(): Promise<void> {
  return new Promise((resolve) => {
    if (typeof requestAnimationFrame === "function") requestAnimationFrame(() => resolve());
    else setTimeout(resolve, 16);
  });
}

/**
 * Scrolls the cursor's box by `dy` and keeps the cursor on screen: `keep` puts it at the
 * same place in the view (`<C-d>`), otherwise it stays unless it left the view (`<C-e>`).
 */
async function scrollWithCursor(
  env: ListEnv,
  pane: HTMLElement,
  active: Element | null,
  dy: number,
  keep: boolean,
): Promise<void> {
  const row = currentRow(env, pane, active);
  const box = row !== null ? scrollerOf(row) : scrollerIn(pane);
  if (box === null) return;
  const offset = row !== null ? row.getBoundingClientRect().top : 0;
  const before = box.scrollTop;
  box.scrollTop = Math.max(0, before + dy);
  // A virtualised pane draws the rows for the new place on its next frame.
  if (env.cursor.modelOf(pane) !== null) await nextFrame();
  const rows = rowsOf(pane);
  if (rows.length === 0) return;
  const view = box.getBoundingClientRect();
  if (keep) {
    const moved = box.scrollTop !== before;
    const target = moved ? rowNear(rows, box, offset) : dy > 0 ? rows[rows.length - 1] : rows[0];
    if (target != null) focusRow(env, target);
    return;
  }
  if (row === null) return;
  const r = row.getBoundingClientRect();
  if (row.isConnected && r.bottom > view.top && r.top < view.bottom) return;
  const target = rowNear(rows, box, dy > 0 ? view.top : view.bottom - r.height);
  if (target !== null) {
    env.cursor.makeFocusable(target);
    target.focus({ preventScroll: true });
  }
}

/** `<C-d>` and `<C-u>`: half a screen down or up, the cursor with it. */
export function halfScreen(env: ListEnv, pane: HTMLElement, active: Element | null, down: boolean) {
  const row = currentRow(env, pane, active);
  const box = row !== null ? scrollerOf(row) : scrollerIn(pane);
  if (box === null) return;
  if (!measurable(box) && rowsOf(pane).length > 0) {
    moveRows(env, pane, active, down ? HALF_FALLBACK : -HALF_FALLBACK);
    return;
  }
  const half = Math.max(LINE, Math.floor(box.clientHeight / 2));
  void scrollWithCursor(env, pane, active, down ? half : -half, true);
}

/** `<C-f>` and `<C-b>`: a whole screen down or up. */
export function wholeScreen(
  env: ListEnv,
  pane: HTMLElement,
  active: Element | null,
  down: boolean,
) {
  const row = currentRow(env, pane, active);
  const box = row !== null ? scrollerOf(row) : scrollerIn(pane);
  if (box === null) return;
  if (!measurable(box) && rowsOf(pane).length > 0) {
    moveRows(env, pane, active, down ? 2 * HALF_FALLBACK : -2 * HALF_FALLBACK);
    return;
  }
  const page = Math.max(LINE, box.clientHeight - LINE);
  void scrollWithCursor(env, pane, active, down ? page : -page, true);
}

/** `<C-e>` and `<C-y>`: scroll by lines; the cursor stays unless it leaves the view. */
export function scrollLines(env: ListEnv, pane: HTMLElement, active: Element | null, n: number) {
  void scrollWithCursor(env, pane, active, n * LINE, false);
}

/** `zz` `zt` `zb`: the cursor's row in the middle, at the top, at the bottom of the view. */
export function placeRow(
  env: ListEnv,
  pane: HTMLElement,
  active: Element | null,
  where: "center" | "top" | "bottom",
) {
  const row = currentRow(env, pane, active);
  if (row === null) return;
  const box = scrollerOf(row);
  if (box === null) return;
  const view = box.getBoundingClientRect();
  const r = row.getBoundingClientRect();
  const delta =
    where === "top"
      ? r.top - view.top
      : where === "bottom"
        ? r.bottom - view.bottom
        : r.top + r.height / 2 - (view.top + view.height / 2);
  box.scrollTop = Math.max(0, box.scrollTop + delta);
  if (rowOf(document.activeElement, pane) !== row) row.focus({ preventScroll: true });
}

/**
 * Enter on a row: the row's marked action (`data-keys-activate`), else its first link.
 * Returns false (declined) when the focus is not on a row or the row has neither.
 */
export function activateRow(pane: HTMLElement, active: Element | null): boolean {
  const row = rowOf(active, pane);
  if (row === null || active !== row) return false;
  const target =
    row.querySelector<HTMLElement>(`[${KEY_ATTRS.activate}]`) ??
    row.querySelector<HTMLElement>("a[href]");
  if (target === null) return false;
  target.click();
  return true;
}

/** `yy`: the row's `data-keys-copy`, else its text, to the clipboard. */
export function copyRow(env: ListEnv, pane: HTMLElement, active: Element | null): boolean {
  const row = rowOf(active, pane);
  if (row === null) return false;
  const text = (row.getAttribute(KEY_ATTRS.copy) ?? row.textContent ?? "").trim();
  const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
  if (clipboard === undefined || typeof clipboard.writeText !== "function") {
    env.say("Cannot copy here", { error: true });
    return true;
  }
  clipboard.writeText(text).then(
    () => env.say("Copied"),
    () => env.say("Cannot copy here", { error: true }),
  );
  return true;
}

/** Leaves a text field for NORMAL: to its row, its pane's cursor, or the main area. */
export function leaveField(env: ListEnv, field: HTMLElement, modal: HTMLElement | null): void {
  const pane = paneOf(field, modal);
  const row = pane !== null ? rowOf(field, pane) : null;
  if (row !== null && row !== field) {
    focusRow(env, row);
    return;
  }
  if (pane === null) {
    focusMainArea();
    return;
  }
  if (pane === modal) {
    const body = modal.querySelector<HTMLElement>("[data-dialog-body]") ?? modal;
    env.cursor.makeFocusable(body);
    body.focus({ preventScroll: true });
    return;
  }
  void enterPane(env, pane);
}
