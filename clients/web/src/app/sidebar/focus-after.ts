// Where the focus goes when the control it was on leaves the page because of what that
// control did: archiving a session or a project removes its row, and the focus (back on the
// row's menu button) would fall to the page body. The row may go when the call's answer is
// applied or when the server's event arrives, so this waits for the row itself to go.

import { focusIsLost, focusMainArea, tabbables } from "../../common/hooks/focus";
import { KEY_ATTRS } from "../../common/hooks/keys";

/** How long to wait for the row to go before giving up, in ms. */
const WAIT_MS = 30_000;

/**
 * Once `removed` has left the page, focuses `target()` (or the main area when it gives
 * nothing that is still on the page), unless the focus has meanwhile gone somewhere else.
 * Returns a function that stops waiting (for a call that failed: the row stays).
 */
export function focusWhenGone(removed: Element, target: () => HTMLElement | null): () => void {
  if (typeof MutationObserver === "undefined") return () => {};
  let done = false;
  const observer = new MutationObserver(() => {
    if (removed.isConnected) return;
    stop();
    // The Vim keys' cursor may have caught the focus first, on the row now in the removed
    // one's place (a row itself, never a control in it): the place chosen here is better.
    const active = document.activeElement;
    const caught = active instanceof HTMLElement && active.hasAttribute(KEY_ATTRS.row);
    if (!focusIsLost() && !caught) return;
    const el = target();
    if (el?.isConnected === true) el.focus();
    else focusMainArea();
  });
  const timer = setTimeout(() => stop(), WAIT_MS);
  function stop() {
    if (done) return;
    done = true;
    observer.disconnect();
    clearTimeout(timer);
  }
  observer.observe(document.body, { childList: true, subtree: true });
  return stop;
}

/**
 * The first control that Tab reaches inside `el`, when `el` is still on the page. A row of
 * the Vim keys' panes (which is a Tab stop while it holds the cursor) is not a control: the
 * focus goes to the control in it, and the cursor is on the row all the same.
 */
export function firstControl(el: Element | null | undefined): HTMLElement | null {
  if (!(el instanceof HTMLElement) || !el.isConnected) return null;
  return tabbables(el).find((x) => !x.hasAttribute(KEY_ATTRS.row)) ?? null;
}
