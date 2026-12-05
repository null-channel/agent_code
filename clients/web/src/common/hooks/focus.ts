// Keeping the keyboard focus somewhere useful. The focus must never fall to the page body:
// a keyboard user would then start again from the top of the page. These helpers move it to
// the nearest sensible place when the focused control goes away or the route changes.

import { type RefObject, useCallback, useEffect, useLayoutEffect, useRef } from "react";

const EDITABLE =
  '[contenteditable=""], [contenteditable="true"], [contenteditable="plaintext-only"]';

/** Whether `el` takes typed text: a text input, a textarea, a select or editable content. */
export function isTextField(el: Element | null): boolean {
  if (!(el instanceof HTMLElement)) return false;
  // The attribute too: a simulated page (the tests') has no `isContentEditable`.
  if (el.isContentEditable || el.closest(EDITABLE) !== null) return true;
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement) return true;
  if (!(el instanceof HTMLInputElement)) return false;
  const notText = ["button", "checkbox", "radio", "submit", "reset", "image", "file", "range"];
  return !notText.includes(el.type);
}

/** Whether the focus is nowhere: on the body, or on no element at all. */
export function focusIsLost(): boolean {
  const active = document.activeElement;
  return active === null || active === document.body || active === document.documentElement;
}

/** The app's main area (`<main data-main-area>`), which takes the focus when nothing better can. */
export function mainArea(): HTMLElement | null {
  return document.querySelector<HTMLElement>("[data-main-area]") ?? document.querySelector("main");
}

/** Moves the focus to the main area. */
export function focusMainArea(): void {
  mainArea()?.focus({ preventScroll: true });
}

const TABBABLE =
  'a[href], button, input, select, textarea, summary, [tabindex], [contenteditable="true"]';

/**
 * Whether `el` is drawn: not inside `display: none` (a class such as Tailwind's `hidden` at
 * some width), `visibility: hidden` or `content-visibility: hidden`. Where the browser cannot
 * tell (no `checkVisibility`, as in jsdom), it counts as drawn: guessing "not drawn" there
 * would leave nothing to focus.
 */
export function isRendered(el: Element): boolean {
  if (typeof el.checkVisibility !== "function") return true;
  return el.checkVisibility({ visibilityProperty: true });
}

/** Whether `node` could have the focus now: an element that is drawn and not disabled. */
function canHoldFocus(node: Node): boolean {
  if (!(node instanceof HTMLElement)) return false;
  return (
    !node.matches(":disabled") && node.closest("[hidden], [inert]") === null && isRendered(node)
  );
}

/** The elements inside `root` that Tab reaches, in document order. */
export function tabbables(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(TABBABLE)).filter((el) => {
    if (el.tabIndex < 0) return false;
    if ("disabled" in el && (el as HTMLButtonElement).disabled) return false;
    if (el instanceof HTMLInputElement && el.type === "hidden") return false;
    // Inside a hidden or inert container: not reachable.
    if (el.closest("[hidden], [inert]") !== null) return false;
    // Not drawn (a CSS class hides it): the browser's own Tab skips it too.
    if (!isRendered(el)) return false;
    // Inside a closed disclosure only its summary is reachable.
    const closed = el.closest("details:not([open])");
    if (closed !== null && !(el.tagName === "SUMMARY" && el.parentElement === closed)) {
      return false;
    }
    return true;
  });
}

/**
 * Hands the focus on when the focused control inside an element goes away (a button
 * replaced by another, a list that empties, the whole element unmounting) or can no longer
 * hold it (a button disabled while its request is out): `onLost` runs when the focus was
 * inside and has fallen to the body. It gets `true` when the element itself is unmounting.
 * Returns the ref to put on the element.
 */
export function useFocusRescue<T extends HTMLElement>(
  onLost: (unmounting: boolean) => void,
): (el: T | null) => void {
  const inside = useRef(false);
  const node = useRef<T | null>(null);
  const detach = useRef<(() => void) | null>(null);
  const lost = useRef(onLost);
  lost.current = onLost;

  const ref = useCallback((el: T | null) => {
    detach.current?.();
    detach.current = null;
    node.current = el;
    if (el === null) return;
    const onIn = () => {
      inside.current = true;
    };
    const onOut = (e: FocusEvent) => {
      const target = e.target as Node;
      // A control removed while focused may report a blur: it is still "inside" then, so the
      // check after the render can hand the focus on. A real move away clears it; the window
      // losing the focus does not (the focus comes back to the same place).
      queueMicrotask(() => {
        if (!target.isConnected) return;
        const now = document.activeElement;
        if (now !== null && el.contains(now)) return;
        inside.current = false;
        // The control is still there but was disabled or hidden while it had the focus, and
        // the browser dropped the focus to the page (Send, the moment its request goes out).
        // Nobody moved it, so it is handed on now: the control may never be removed.
        if (focusIsLost() && !canHoldFocus(target)) lost.current(false);
      });
    };
    el.addEventListener("focusin", onIn);
    el.addEventListener("focusout", onOut);
    detach.current = () => {
      el.removeEventListener("focusin", onIn);
      el.removeEventListener("focusout", onOut);
    };
  }, []);

  // After every render: the control that had the focus may be gone.
  useLayoutEffect(() => {
    if (inside.current && focusIsLost()) {
      inside.current = false;
      lost.current(false);
    }
  });
  useEffect(
    () => () => {
      if (inside.current && focusIsLost()) {
        inside.current = false;
        lost.current(true);
      }
    },
    [],
  );
  return ref;
}

/**
 * After the route changes, puts the focus on the main area unless it is already inside the
 * new page's content or in a text field (a page that focuses its own field keeps it). Not on
 * the first render: the page has just loaded and the focus is where the browser put it.
 */
export function useRouteFocus(
  path: string,
  main: RefObject<HTMLElement | null>,
  content: RefObject<HTMLElement | null>,
): void {
  const last = useRef(path);
  useEffect(() => {
    if (last.current === path) return;
    last.current = path;
    const active = document.activeElement;
    if (active !== null && content.current?.contains(active) === true) return;
    if (isTextField(active)) return;
    main.current?.focus({ preventScroll: true });
  }, [path, main, content]);
}
