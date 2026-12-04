// The keyboard side of anything modal (a dialog, the phone's sidebar drawer, the desktop
// shell's own dialogs): the focus moves in when it opens, Tab and Shift+Tab stay inside from
// wherever the focus starts, Escape closes it, and the focus goes back to what opened it on
// close, or to the trap still open underneath, or to the main area. Traps stack: one opened
// from another (the trust dialog from the new-session dialog) takes the keys until it closes.
//
// Escape goes to the innermost thing that handles it first: an open menu, a completion list,
// a search field with text. Those handle it on their own element and call `preventDefault`;
// the trap listens after them (the bubble phase on `document`, below React's root and portal
// listeners) and closes only on an Escape nobody handled. Tab is taken earlier (the capture
// phase), so no control inside can let the focus out.

import { type RefObject, useEffect, useRef } from "react";
import { focusIsLost, focusMainArea, isRendered, tabbables } from "./focus";

export interface FocusTrapOptions {
  /** Escape pressed while this trap is the top one. Without it Escape does nothing here. */
  readonly onEscape?: () => void;
  /** Where the focus goes on open. Default: the first field, else the container. */
  readonly initialFocus?: () => HTMLElement | null;
}

interface Trap {
  readonly el: HTMLElement;
  /** Where the focus goes when this trap gets it back: as on open. */
  readonly start: () => HTMLElement;
}

/** Open traps, oldest first; only the last one answers keys. */
const stack: Trap[] = [];

const FIELDS = "input:not([disabled]), select:not([disabled]), textarea:not([disabled])";

/**
 * The container of the top open trap (a dialog, the drawer), or null when none is open.
 * Something that would move the focus on its own (a new request, a panel) leaves it alone
 * while the focus belongs to a trap the target is not in.
 */
export function topTrap(): HTMLElement | null {
  return stack[stack.length - 1]?.el ?? null;
}

/** Whether moving the focus to `target` would take it out of an open trap. */
export function wouldLeaveTrap(target: Node | null): boolean {
  const top = topTrap();
  return top !== null && (target === null || !top.contains(target));
}

/** Whether `a` comes after `b` in document order (inside `b` counts as after). */
function after(a: Node, b: Node): boolean {
  return (b.compareDocumentPosition(a) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
}

/** For an element in an open menu, the button that controls the menu; else the element. */
function menuOwner(root: HTMLElement, el: Element | null): Element | null {
  const menu = el?.closest('[role="menu"]');
  if (menu === null || menu === undefined || menu.id === "") return el;
  for (const owner of root.querySelectorAll("[aria-controls]")) {
    if (owner.getAttribute("aria-controls") === menu.id) return owner;
  }
  return el;
}

/**
 * Moves the focus for a Tab press inside `root`; returns whether it did. A container that is
 * not drawn (a drawer hidden by a wider window) takes nothing: Tab is the browser's again.
 */
function moveTab(root: HTMLElement, back: boolean): boolean {
  if (!isRendered(root)) return false;
  // An open menu's items are left out, and Tab in one counts from the menu's button: the
  // menu closes on Tab and the focus moves on from its button (Menu.tsx).
  const items = tabbables(root).filter((x) => x.closest('[role="menu"]') === null);
  const active = menuOwner(root, document.activeElement);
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
    const self: Trap = {
      el,
      start: () => opts.current.initialFocus?.() ?? el.querySelector<HTMLElement>(FIELDS) ?? el,
    };
    stack.push(self);
    self.start().focus();

    const onTab = (e: KeyboardEvent) => {
      if (stack[stack.length - 1] !== self) return;
      if (e.key !== "Tab" || e.altKey || e.ctrlKey || e.metaKey) return;
      if (moveTab(el, e.shiftKey)) e.preventDefault();
    };
    const onEscape = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || stack[stack.length - 1] !== self) return;
      // Handled inside already (a menu closed, a list closed, a field cleared).
      if (e.defaultPrevented) return;
      // An input method uses Escape to cancel what it is composing.
      if (e.isComposing || e.keyCode === 229) return;
      const handler = opts.current.onEscape;
      if (handler === undefined) return;
      e.preventDefault();
      handler();
    };
    document.addEventListener("keydown", onTab, true);
    document.addEventListener("keydown", onEscape);
    return () => {
      document.removeEventListener("keydown", onTab, true);
      document.removeEventListener("keydown", onEscape);
      const at = stack.indexOf(self);
      if (at >= 0) stack.splice(at, 1);
      // Only when the focus was left inside (or fell to the body): if something else took
      // it meanwhile (a route change focusing the page), it stays there.
      const active = document.activeElement;
      if (!focusIsLost() && (active === null || !el.contains(active))) return;
      const under = stack[stack.length - 1];
      const back =
        before instanceof HTMLElement && before !== document.body && before.isConnected
          ? before
          : null;
      if (back !== null && (under === undefined || under.el.contains(back))) {
        back.focus();
        // A button that is not drawn now (the drawer's, once the window is wide) cannot
        // take it.
        if (document.activeElement === back) return;
      }
      if (under?.el.isConnected === true) {
        // The opener went (the trust banner's button, once trusted), and a trap is still open
        // underneath: the focus stays in it, not on the page behind it.
        under.start().focus();
      } else {
        focusMainArea();
      }
    };
  }, [open, container]);
}
