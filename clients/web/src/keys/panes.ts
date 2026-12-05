// Moving between panes: `h` `l` (and `<C-w>h` `<C-w>l`) to the pane on the left or right,
// `<C-w>w` to the next one round, `<C-w>p` back to the one before. The panes are the shown
// marked panes that hold no other pane, in document order, which is left to right in this
// app's layouts (the sidebar, then the main area's own panes).

import type { Cursor } from "./cursor";
import { KEY_ATTRS, leafPanes, mainPane } from "./dom";
import { enterPane, type ListEnv } from "./list";

/**
 * Where the focus is among `panes`: the index of the pane holding it, or (for the focus in a
 * pane that holds others, such as the main area) the place just before its first pane.
 */
function position(panes: HTMLElement[], active: Element | null): number {
  if (active === null) return -1;
  const at = panes.findIndex((p) => p.contains(active));
  if (at >= 0) return at;
  // On a pane that holds others, one of them primary: the cursor counts as being in that one.
  const primary = panes.findIndex((p) => active.contains(p) && p.hasAttribute(KEY_ATTRS.primary));
  if (primary >= 0) return primary;
  const following = panes.findIndex(
    (p) => (active.compareDocumentPosition(p) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0,
  );
  return following < 0 ? panes.length - 0.5 : following - 0.5;
}

/** The pane list, with the main area when no view inside it marks panes of its own. */
function destinations(): HTMLElement[] {
  return leafPanes();
}

/** `h` (-1) and `l` (+1). Returns false when there is no pane that way. */
export function movePane(env: ListEnv, active: Element | null, dir: -1 | 1): boolean {
  const panes = destinations();
  if (panes.length === 0) return false;
  const at = position(panes, active ?? mainPane());
  const next = Number.isInteger(at) ? at + dir : dir > 0 ? Math.ceil(at) : Math.floor(at);
  const target = panes[next];
  if (target === undefined) return false;
  void enterPane(env, target);
  return true;
}

/** `<C-w>w`: the next pane, round to the first after the last. */
export function cyclePane(env: ListEnv, active: Element | null): boolean {
  const panes = destinations();
  if (panes.length === 0) return false;
  const at = position(panes, active ?? mainPane());
  const next = Number.isInteger(at) ? (at + 1) % panes.length : Math.ceil(at) % panes.length;
  const target = panes[next];
  if (target === undefined) return false;
  void enterPane(env, target);
  return true;
}

/** `<C-w>p`: the pane the cursor was in before this one. */
export function previousPane(env: ListEnv, cursor: Cursor): boolean {
  const pane = cursor.previousPane();
  if (pane === null) return false;
  void enterPane(env, pane);
  return true;
}
