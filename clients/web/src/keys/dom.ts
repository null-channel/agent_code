// What the engine reads from the page: panes and rows marked with data attributes, the open
// modal dialog, text fields and controls. Nothing here knows any one screen.

import { isRendered, isTextField, mainArea } from "../common/hooks/focus";

/** The data attributes a view marks its page with. */
export const KEY_ATTRS = {
  /** A pane: `data-keys-pane="<name>"`. Its cursor is remembered by name. */
  pane: "data-keys-pane",
  /** A row in a pane: `data-keys-row="<stable id>"`. The engine makes it focusable. */
  row: "data-keys-row",
  /**
   * On a pane that stands beside others in the main area: the one the list keys act on while
   * the focus is on the main area itself (the page, next to a list of pages).
   */
  primary: "data-keys-primary",
  /** The view's prompt (the field `i` and `gi` go to): `data-keys-prompt`. */
  prompt: "data-keys-prompt",
  /** Inside a row: what Enter on the row clicks (else the row's first link). */
  activate: "data-keys-activate",
  /** On a row: the text `yy` copies (else the row's text). */
  copy: "data-keys-copy",
  /** An element hint mode labels although it is no button, link or field. */
  hint: "data-keys-hint",
} as const;

const PANE = `[${KEY_ATTRS.pane}]`;
const ROW = `[${KEY_ATTRS.row}]`;

/** Whether `el` is drawn and reachable: rendered, not under `hidden`, `inert` or `aria-hidden`. */
export function isShown(el: Element): boolean {
  return el.closest('[hidden], [inert], [aria-hidden="true"]') === null && isRendered(el);
}

/** Whether keys typed with the focus on `el` type text: a text field or editable content. */
export function takesText(el: Element | null): boolean {
  return isTextField(el) && !(el instanceof HTMLSelectElement);
}

const CONTROL_ROLES = new Set([
  "button",
  "link",
  "checkbox",
  "switch",
  "radio",
  "tab",
  "option",
  "menuitem",
  "menuitemradio",
  "menuitemcheckbox",
  "slider",
  "separator",
  "spinbutton",
  "combobox",
  "treeitem",
]);

/**
 * Whether `el` is a control whose Enter, Space and arrow keys are its own: a button, a link,
 * a checkbox, a select, a summary, or anything with such a role.
 */
export function isControl(el: Element | null): boolean {
  if (!(el instanceof HTMLElement)) return false;
  if (el instanceof HTMLButtonElement || el instanceof HTMLSelectElement) return true;
  if (el instanceof HTMLAnchorElement && el.hasAttribute("href")) return true;
  if (el instanceof HTMLInputElement) return true;
  if (el.tagName === "SUMMARY") return true;
  const role = el.getAttribute("role");
  return role !== null && CONTROL_ROLES.has(role);
}

/** Widgets that keep every key of their own while the focus is inside them. */
const WIDGETS =
  '[role="menu"], [role="menubar"], [role="listbox"], [role="tree"], [role="grid"], [role="treegrid"]';

/** Whether the focus in `el` is inside a menu, list box, tree or grid. */
export function inWidget(el: Element | null): boolean {
  return el?.closest(WIDGETS) != null;
}

/**
 * The open modal dialog on top, found by `aria-modal` (which the desktop shell's own dialogs
 * carry too), or null. Dialogs portal to the end of the page, so the last one is on top.
 */
export function topModal(): HTMLElement | null {
  const all = document.querySelectorAll<HTMLElement>('[aria-modal="true"]');
  for (let i = all.length - 1; i >= 0; i--) {
    const el = all[i] as HTMLElement;
    if (isShown(el)) return el;
  }
  return null;
}

/** The pane that holds `el`: the nearest marked one, else (in a dialog) the dialog. */
export function paneOf(el: Element | null, modal: HTMLElement | null): HTMLElement | null {
  const pane = el?.closest<HTMLElement>(PANE) ?? null;
  if (modal !== null) return pane !== null && modal.contains(pane) ? pane : modal;
  return pane;
}

/** The marked pane a row belongs to. */
function ownerPane(row: Element): Element | null {
  return row.parentElement?.closest(PANE) ?? null;
}

/** Whether `row` is one of `pane`'s own rows (not a row of a pane inside it). */
function belongs(row: Element, pane: HTMLElement): boolean {
  if (!pane.contains(row)) return false;
  const owner = ownerPane(row);
  // A dialog is a pane without the mark: its rows are those in no marked pane of its own.
  return pane.matches(PANE) ? owner === pane : owner === null || !pane.contains(owner);
}

/** The row that holds `el`, if it is one of `pane`'s own. */
export function rowOf(el: Element | null, pane: HTMLElement | null): HTMLElement | null {
  const row = el?.closest<HTMLElement>(ROW) ?? null;
  if (row === null || pane === null) return row;
  return belongs(row, pane) ? row : null;
}

/** The rows of a pane that are shown, in document order (not those of panes inside it). */
export function rowsOf(pane: HTMLElement, shownOnly = true): HTMLElement[] {
  return Array.from(pane.querySelectorAll<HTMLElement>(ROW)).filter(
    (row) => belongs(row, pane) && (!shownOnly || isShown(row)),
  );
}

/** The id of a row (`data-keys-row`). */
export function rowId(row: Element): string {
  return row.getAttribute(KEY_ATTRS.row) ?? "";
}

/** The name of a pane (`data-keys-pane`), or "" for a dialog used as one. */
export function paneName(pane: Element): string {
  return pane.getAttribute(KEY_ATTRS.pane) ?? "";
}

/** The marked panes inside `root` (or the page) that are shown, in document order. */
export function panesIn(root: ParentNode = document, shownOnly = true): HTMLElement[] {
  const all = Array.from(root.querySelectorAll<HTMLElement>(PANE));
  return shownOnly ? all.filter(isShown) : all;
}

/**
 * The panes `h`, `l` and `<C-w>w` move between: every shown pane that holds no other shown
 * pane, in document order (left to right in this app's layouts).
 */
export function leafPanes(root: ParentNode = document): HTMLElement[] {
  const all = panesIn(root);
  return all.filter((p) => !all.some((q) => q !== p && p.contains(q)));
}

/**
 * Of the panes inside `pane`, the one the cursor is in while the focus is on `pane` itself:
 * the one marked primary, else the first. Null when it holds none.
 */
export function homeLeaf(pane: HTMLElement): HTMLElement | null {
  const inner = leafPanes(pane).filter((p) => p !== pane);
  return inner.find((p) => p.hasAttribute(KEY_ATTRS.primary)) ?? inner[0] ?? null;
}

/** The main area: `<main data-main-area>`. */
export function mainPane(): HTMLElement | null {
  return mainArea();
}

/** Whether `el` scrolls vertically (has more content than it shows). */
function scrolls(el: HTMLElement): boolean {
  return el.scrollHeight > el.clientHeight + 1;
}

/**
 * The box that scrolls for `el`: the nearest ancestor (or itself) with more content than it
 * shows, else the page's scrolling element.
 */
export function scrollerOf(el: HTMLElement): HTMLElement | null {
  for (let at: HTMLElement | null = el; at !== null; at = at.parentElement) {
    if (scrolls(at)) return at;
  }
  return (document.scrollingElement as HTMLElement | null) ?? null;
}

/**
 * The box to scroll in a pane without rows: a dialog's body, else the first box inside that
 * scrolls, else the pane itself.
 */
export function scrollerIn(pane: HTMLElement): HTMLElement {
  const body = pane.querySelector<HTMLElement>("[data-dialog-body]");
  if (body !== null) return body;
  if (scrolls(pane)) return pane;
  for (const el of pane.querySelectorAll<HTMLElement>("*")) {
    if (scrolls(el) && isShown(el)) return el;
  }
  return pane;
}

/** The first text field in `root` that can take the caret. */
export function firstField(root: ParentNode): HTMLElement | null {
  for (const el of root.querySelectorAll<HTMLElement>(
    'input, textarea, [contenteditable="true"], [contenteditable=""]',
  )) {
    if (!takesText(el) || !isShown(el)) continue;
    if ((el as HTMLInputElement).disabled === true || el.matches(":disabled")) continue;
    return el;
  }
  return null;
}
