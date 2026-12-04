// The keyboard side of anything modal (a dialog, the phone's sidebar drawer, the desktop
// shell's own dialogs): the focus moves in when it opens, Tab and Shift+Tab stay inside from
// wherever the focus starts, Escape closes it, and the focus goes back to what opened it on
// close, or to the main area when that is gone. Traps stack: one opened from another (the
// trust dialog from the new-session dialog) takes the keys until it closes.

import { type RefObject, useEffect, useRef } from "react";
import { focusIsLost, focusMainArea, tabbables } from "./focus";

export interface FocusTrapOptions {
  /** Escape pressed while this trap is the top one. Without it Escape does nothing here. */
  readonly onEscape?: () => void;
  /** Where the focus goes on open. Default: the first field, else the container. */
  readonly initialFocus?: () => HTMLElement | null;
}

/** Open traps, oldest first; only the last one answers keys. */
const stack: object[] = [];

const FIELDS = "input:not([disabled]), select:not([disabled]), textarea:not([disabled])";

/** Whether `a` comes after `b` in document order (inside `b` counts as after). */
function after(a: Node, b: Node): boolean {
  return (b.compareDocumentPosition(a) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
}

/** Moves the focus for a Tab press inside `root`; returns whether it did. */
function moveTab(root: HTMLElement, back: boolean): boolean {
  const items = tabbables(root);
  const active = document.activeElement;
  if (items.length === 0) {
    root.focus();
    return true;
  }
  const first = items[0] as HTMLElement;
  const last = items[items.length - 1] as HTMLElement;
  const at = active instanceof HTMLElement ? items.indexOf(active) : -1;
  if (at === -1) {
    // From the container itself, a scrolling body, or anything not in the Tab order: the
    // next stop in document order, wrapping around; from outside, the first or the last.
    if (active === null || !root.contains(active)) {
      (back ? last : first).focus();
    } else if (back) {
      (items.filter((x) => !after(x, active)).pop() ?? last).focus();
    } else {
      (items.find((x) => after(x, active)) ?? first).focus();
    }
    return true;
  }
  if (back && at === 0) {
    last.focus();
    return true;
  }
  if (!back && at === items.length - 1) {
    first.focus();
    return true;
  }
  return false;
}

/**
 * Traps the focus in `container` while `open`. The container should be focusable
 * (`tabIndex={-1}`) for when it holds nothing else that is.
 */
export function useFocusTrap(
  open: boolean,
  container: RefObject<HTMLElement | null>,
  options: FocusTrapOptions = {},
): void {
  const opts = useRef(options);
  opts.current = options;

  useEffect(() => {
    if (!open) return;
    const el = container.current;
    if (el === null) return;
    const before = document.activeElement;
    const self = {};
    stack.push(self);
    const initial = opts.current.initialFocus?.() ?? el.querySelector<HTMLElement>(FIELDS) ?? el;
    initial.focus();

    const onKey = (e: KeyboardEvent) => {
      if (stack[stack.length - 1] !== self) return;
      if (e.key === "Escape") {
        // An input method uses Escape to cancel what it is composing.
        if (e.isComposing || e.keyCode === 229) return;
        const onEscape = opts.current.onEscape;
        if (onEscape === undefined) return;
        e.stopPropagation();
        e.preventDefault();
        onEscape();
        return;
      }
      if (e.key !== "Tab" || e.altKey || e.ctrlKey || e.metaKey) return;
      if (moveTab(el, e.shiftKey)) e.preventDefault();
    };
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      const at = stack.indexOf(self);
      if (at >= 0) stack.splice(at, 1);
      // Only when the focus was left inside (or fell to the body): if something else took
      // it meanwhile (a route change focusing the page), it stays there.
      const active = document.activeElement;
      if (!focusIsLost() && (active === null || !el.contains(active))) return;
      if (before instanceof HTMLElement && before !== document.body && before.isConnected) {
        before.focus();
      } else {
        focusMainArea();
      }
    };
  }, [open, container]);
}
