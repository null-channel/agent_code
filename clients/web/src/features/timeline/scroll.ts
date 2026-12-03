// Scrolling around the shared virtualised list: whether the person is at the end (for the
// "jump to latest" control), jumping there, and keeping their place when older items are
// added above. `VirtualList` follows the end by itself while it is there; these hooks work
// on its scroll element, the wrapper's first child, without changing the shared component.

import { type RefObject, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

/** How close to the end still counts as at the end, in px (the same as `VirtualList`). */
export const AT_END_SLACK = 48;

/** The list's scroll element inside `wrapper`. */
export function scrollerOf(wrapper: HTMLElement | null): HTMLElement | null {
  const el = wrapper?.firstElementChild;
  return el instanceof HTMLElement ? el : null;
}

/**
 * False only for a list that has not scrolled yet and holds more than fits: it is at scroll
 * position 0 because it has just mounted, before it follows the end, not because the person
 * went to the top.
 */
export function topInView(el: HTMLElement, scrolled: boolean): boolean {
  return scrolled || el.scrollHeight - el.clientHeight <= AT_END_SLACK;
}

function isAtEnd(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight < AT_END_SLACK;
}

/**
 * Whether the list is scrolled to its end, and a function that goes there. Starts true:
 * the list starts at the end.
 */
export function useAtEnd(
  wrapper: RefObject<HTMLElement | null>,
  /** Changes when the scroll element is replaced. */
  scrollerKey: unknown,
): {
  readonly atEnd: boolean;
  readonly atEndRef: RefObject<boolean>;
  /** True once the list has scrolled at all (it follows the end first, then the person). */
  readonly scrolledRef: RefObject<boolean>;
  readonly jumpToEnd: () => void;
} {
  const [atEnd, setAtEnd] = useState(true);
  const atEndRef = useRef(true);
  const scrolledRef = useRef(false);
  useEffect(() => {
    void scrollerKey;
    const el = scrollerOf(wrapper.current);
    if (el === null) return;
    const update = () => {
      const now = isAtEnd(el);
      atEndRef.current = now;
      setAtEnd(now);
    };
    // Read again on the next frame too: a scroll the list makes itself can come before the
    // content's new height is drawn.
    let frame: number | null = null;
    const onScroll = () => {
      scrolledRef.current = true;
      update();
      if (frame !== null) cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        frame = null;
        update();
      });
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      el.removeEventListener("scroll", onScroll);
      if (frame !== null) cancelAnimationFrame(frame);
    };
  }, [wrapper, scrollerKey]);
  // After each update: the list may have reached the end without a scroll event of its own
  // (it followed the end before the content's height caught up). Only ever sets it back:
  // leaving the end is a scroll, seen above.
  useEffect(() => {
    if (atEndRef.current) return;
    const el = scrollerOf(wrapper.current);
    if (el !== null && isAtEnd(el)) {
      atEndRef.current = true;
      setAtEnd(true);
    }
  });
  const jumpToEnd = useCallback(() => {
    const el = scrollerOf(wrapper.current);
    if (el === null) return;
    el.scrollTop = el.scrollHeight;
    // Browsers fire `scroll` for the change; say so at once, so the list follows the end
    // again from the next update (and so does a page without layout).
    el.dispatchEvent(new Event("scroll"));
  }, [wrapper]);
  return { atEnd, atEndRef, scrolledRef, jumpToEnd };
}

/**
 * Keeps the person's place when rows are added or removed above what they are reading
 * (older history, the "load earlier" row): when the first row changes and the list is not
 * at its end, the scroll position moves by the change in height. Rows already measured
 * keep their size, so the change is the height of what was added above.
 */
export function useKeepPlace(
  wrapper: RefObject<HTMLElement | null>,
  firstKey: string | undefined,
  atEndRef: RefObject<boolean>,
): void {
  const last = useRef<{ key: string | undefined; height: number } | null>(null);
  useLayoutEffect(() => {
    const el = scrollerOf(wrapper.current);
    if (el === null) return;
    const prev = last.current;
    const height = el.scrollHeight;
    if (prev !== null && prev.key !== firstKey && !atEndRef.current) {
      const delta = height - prev.height;
      if (delta !== 0) el.scrollTop += delta;
    }
    last.current = { key: firstKey, height: el.scrollHeight };
  });
}
