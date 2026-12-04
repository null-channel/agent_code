// A box that scrolls must be reachable from the keyboard: the arrow keys, Page Up and Down,
// Home and End scroll the focused element, and a box holding only text has nothing else to
// focus. Making every such box a Tab stop would add one for each short code block, so the
// box becomes focusable (and named, as a region) only while its content does not fit. A box
// that fits is no landmark either: a page of diffs would otherwise be a page of regions.

import { type RefObject, useLayoutEffect, useRef, useState } from "react";

export interface ScrollAreaProps {
  readonly tabIndex?: number;
  readonly role?: "region";
  readonly "aria-label"?: string;
  readonly "data-scroll-area"?: "" | "scrolls";
}

/** Whether `el`'s content is larger than the element, in either direction. */
export function overflows(el: HTMLElement): boolean {
  return el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1;
}

/**
 * The props that make the element in `ref` a keyboard-scrollable region named `label` while
 * its content overflows. Measured after every render and whenever the element is resized.
 * With `always`, the element can always take the focus from code (`tabIndex` -1 while
 * nothing overflows), for a box the focus is handed to when the control in it goes away.
 *
 * The element may come and go while the caller stays mounted (a dialog's body exists only
 * while the dialog is open): the size is watched on whichever element the ref holds after
 * each render.
 */
export function useScrollArea(
  ref: RefObject<HTMLElement | null>,
  label: string,
  always = false,
): ScrollAreaProps {
  const [scrolls, setScrolls] = useState(false);
  const watched = useRef<{ el: HTMLElement; observer: ResizeObserver } | null>(null);
  // After every render: the content may have changed without the box changing size, and the
  // element may be another one, or none.
  useLayoutEffect(() => {
    const el = ref.current;
    if (el !== null) setScrolls(overflows(el));
    if (watched.current?.el === el) return;
    watched.current?.observer.disconnect();
    watched.current = null;
    if (el === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setScrolls(overflows(el)));
    observer.observe(el);
    watched.current = { el, observer };
  });
  useLayoutEffect(
    () => () => {
      watched.current?.observer.disconnect();
      watched.current = null;
    },
    [],
  );
  if (scrolls) {
    return { tabIndex: 0, role: "region", "aria-label": label, "data-scroll-area": "scrolls" };
  }
  if (always) return { tabIndex: -1, "data-scroll-area": "" };
  return {};
}
