// The cursor is the focus. This module keeps what the engine knows about it:
//
// - each pane's last row, by the pane's name, so moving back to a pane lands where it was;
// - the pane before the current one, for `<C-w>p`;
// - the rows' tab stops: the pane's current row is `tabindex="0"`, its other rows `-1`, so
//   Tab still enters each pane once (the original values come back when the keys are off);
// - "the cursor is never nowhere": when the focused row goes away, the focus moves to the
//   nearest row left in its pane, else to the pane, else to the main area;
// - the row models of panes that supply their own rows (a virtualised list).

import { focusIsLost, focusMainArea } from "../common/hooks/focus";
import { KEY_ATTRS, leafPanes, paneName, panesIn, rowId, rowOf, rowsOf } from "./dom";

/**
 * The rows of a pane that holds only the rows near the screen in the page (a virtualised
 * list). Ids are the rows' `data-keys-row` values.
 */
export interface RowModel {
  /** The row `n` rows after `from` (before it for a negative `n`), stopping at either end. */
  step(from: string, n: number): string | null;
  /** The first row, or null when there is none. */
  first(): string | null;
  /** The last row, or null when there is none. */
  last(): string | null;
  /**
   * The row `12G` and `12gg` go to (in a conversation: turn 12). Default: the twelfth row.
   * Null when there is no such row.
   */
  numbered?(n: number): string | null;
  /**
   * Makes the row exist in the page and scrolls it into view (by writing the scroller's
   * `scrollTop`); returns its element, at once or once it is drawn, or null.
   */
  reveal(id: string): HTMLElement | null | Promise<HTMLElement | null>;
}

interface ModelEntry {
  readonly pane: () => HTMLElement | null;
  readonly model: () => RowModel | null;
}

/** Where the focus was last on a row. */
interface LastRow {
  readonly row: HTMLElement;
  readonly pane: HTMLElement;
  readonly index: number;
}

const CURRENT = '[aria-current]:not([aria-current="false"])';

/** Whether `row` is, or holds, its list's current item. */
function isCurrent(row: HTMLElement): boolean {
  return row.matches(CURRENT) || row.querySelector(CURRENT) !== null;
}

export class Cursor {
  private readonly rows = new Map<string, string>();
  private readonly models = new Set<ModelEntry>();
  /** Elements whose `tabindex` the engine set, with the value they had before. */
  private readonly touched = new Map<HTMLElement, string | null>();
  private last: LastRow | null = null;
  private current: HTMLElement | null = null;
  private previous: HTMLElement | null = null;

  /** Follows the focus and the page until the returned function is called. */
  attach(win: Window): () => void {
    const onFocus = (e: FocusEvent) => this.focused(e.target);
    const onBlur = (e: FocusEvent) => {
      const target = e.target;
      // Moved away on purpose (a click elsewhere, Tab): nothing to rescue. Removed: rescue.
      queueMicrotask(() => {
        if (this.last !== null && this.last.row === target && (target as Node).isConnected) {
          if (document.activeElement !== target) this.last = null;
        }
      });
    };
    win.addEventListener("focusin", onFocus, true);
    win.addEventListener("focusout", onBlur, true);
    const observer = new MutationObserver(() => this.pageChanged());
    observer.observe(win.document.body, { childList: true, subtree: true });
    this.pageChanged();
    return () => {
      win.removeEventListener("focusin", onFocus, true);
      win.removeEventListener("focusout", onBlur, true);
      observer.disconnect();
      this.restoreTabStops();
      this.last = null;
    };
  }

  /** Registers a pane's row model until the returned function is called. */
  addModel(pane: () => HTMLElement | null, model: () => RowModel | null): () => void {
    const entry = { pane, model };
    this.models.add(entry);
    return () => this.models.delete(entry);
  }

  /** The row model of `pane`, if it supplies one. */
  modelOf(pane: HTMLElement): RowModel | null {
    for (const e of this.models) if (e.pane() === pane) return e.model();
    return null;
  }

  /** The row the pane's cursor was last on, if it is still in the page. */
  remembered(pane: HTMLElement): HTMLElement | null {
    const id = this.rows.get(paneName(pane));
    if (id === undefined) return null;
    return rowsOf(pane).find((r) => rowId(r) === id) ?? null;
  }

  /**
   * Where the cursor goes when it comes into `pane`: the row it was last on, else the pane's
   * current item (the row that is, or holds, the element marked `aria-current`: the open
   * session in the sidebar, the shown page in a list of pages).
   */
  home(pane: HTMLElement): HTMLElement | null {
    return this.remembered(pane) ?? rowsOf(pane).find(isCurrent) ?? null;
  }

  /** The id of the row the pane's cursor was last on. */
  rememberedId(pane: HTMLElement): string | null {
    return this.rows.get(paneName(pane)) ?? null;
  }

  /** The pane the cursor was in before the current one, if it is still shown. */
  previousPane(): HTMLElement | null {
    const p = this.previous;
    return p?.isConnected ? p : null;
  }

  private focused(target: EventTarget | null): void {
    if (!(target instanceof HTMLElement)) return;
    const leaf = leafPanes().find((p) => p.contains(target)) ?? null;
    if (leaf !== null && leaf !== this.current) {
      if (this.current !== null) this.previous = this.current;
      this.current = leaf;
    }
    const pane = target.closest<HTMLElement>(`[${KEY_ATTRS.pane}]`);
    if (pane === null) return;
    const row = rowOf(target, pane);
    if (row === null) return;
    this.rows.set(paneName(pane), rowId(row));
    const rows = rowsOf(pane);
    this.last = { row, pane, index: Math.max(0, rows.indexOf(row)) };
    this.syncPane(pane, row, rows);
  }

  /** After the page changed: tab stops for new rows, and the focus if its row went away. */
  private pageChanged(): void {
    for (const el of this.touched.keys()) if (!el.isConnected) this.touched.delete(el);
    // Runs after every change to the page (each streamed item): no visibility checks here,
    // which would make the browser compute styles each time; a hidden row's stop is harmless.
    for (const pane of panesIn(document, false)) {
      const rows = rowsOf(pane, false);
      if (rows.length === 0) continue;
      const id = this.rows.get(paneName(pane));
      this.syncPane(pane, rows.find((r) => rowId(r) === id) ?? null, rows);
    }
    this.rescue();
  }

  private rescue(): void {
    const last = this.last;
    if (last === null || last.row.isConnected || !focusIsLost()) return;
    this.last = null;
    if (!last.pane.isConnected) {
      focusMainArea();
      return;
    }
    const rows = rowsOf(last.pane);
    const again = rows.find((r) => rowId(r) === rowId(last.row));
    const target = again ?? rows[Math.min(last.index, rows.length - 1)];
    if (target !== undefined) {
      target.focus({ preventScroll: true });
      return;
    }
    this.makeFocusable(last.pane);
    last.pane.focus({ preventScroll: true });
  }

  /**
   * One tab stop per pane: `current` (else the first row) is 0, the other rows -1. A pane the
   * cursor has not been in remembers no row: its first row is whichever is first when the
   * cursor comes (a list that fills after it was first drawn starts at its top).
   */
  private syncPane(_pane: HTMLElement, current: HTMLElement | null, rows: HTMLElement[]): void {
    const stop = current !== null && rows.includes(current) ? current : rows[0];
    for (const row of rows) this.setTabIndex(row, row === stop ? "0" : "-1");
  }

  /** Gives `el` a `tabindex` of -1 when it has none, so it can take the focus from code. */
  makeFocusable(el: HTMLElement): void {
    if (!el.hasAttribute("tabindex")) this.setTabIndex(el, "-1");
  }

  private setTabIndex(el: HTMLElement, value: string): void {
    const now = el.getAttribute("tabindex");
    if (now === value) return;
    if (!this.touched.has(el)) this.touched.set(el, now);
    el.setAttribute("tabindex", value);
  }

  private restoreTabStops(): void {
    for (const [el, before] of this.touched) {
      if (!el.isConnected) continue;
      if (before === null) el.removeAttribute("tabindex");
      else el.setAttribute("tabindex", before);
    }
    this.touched.clear();
  }
}
