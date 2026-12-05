// A virtualised list of rows with measured, variable heights (on @tanstack/react-virtual).
// Only the rows near the viewport mount. Built for conversations:
//
// - it can follow the end while new rows arrive or the last row grows, and says whether it
//   is at the end (`onAtEndChange`); `handleRef.current.scrollToEnd()` goes there;
// - rows added or removed above what the person reads keep their place: the list anchors on
//   the row at the top of the viewport, by its measured position, not an estimate;
// - it asks for older rows when its first row comes into view (`onReachStart`);
// - measurements are kept across updates: they are rebuilt only when the rows' keys change,
//   so a row that grows (a streamed reply) costs that row, not the whole list;
// - without a height (a hidden tab, a page without layout) it shows the newest rows as a
//   plain bounded list instead of nothing;
// - for the keys (docs/keyboard.md 6), its handle says where a row is and brings it into
//   view by writing the scroller's `scrollTop`, and `keepMounted` keeps one row (the
//   cursor's) in the page while it is scrolled away.

import { defaultRangeExtractor, type Range, useVirtualizer } from "@tanstack/react-virtual";
import {
  type ReactNode,
  type Ref,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { isTextField } from "../hooks/focus";
import { cx } from "./cx";
import { SCROLL_FOCUS } from "./ScrollArea";

/** How close to the end still counts as at the end, in px. */
export const AT_END_SLACK = 48;

/** Rows shown as a plain list when the viewport has no height. */
export const FLAT_LIMIT = 200;

/** What a list's owner can ask of it. */
export interface VirtualListHandle {
  /** Scrolls to the end; the list follows the end again (with `follow`). */
  scrollToEnd(): void;
  /** Whether the list is scrolled to its end (within `AT_END_SLACK`). */
  isAtEnd(): boolean;
  /** The scrolling element, once mounted. */
  readonly element: HTMLElement | null;
  /** The index of the row with this key, or -1. */
  indexOf(key: string): number;
  /**
   * Where the row at `index` sits in the list's content, in px from its top (measured, else
   * estimated), or null without a viewport or such a row.
   */
  rowBounds(index: number): { readonly start: number; readonly end: number } | null;
  /**
   * Scrolls the least that brings the row at `index` into view, by writing `scrollTop`
   * (never the virtualiser's own scrolling, which keeps steering for several frames). A
   * place away from the end stops following the end, as scrolling up does.
   */
  revealIndex(index: number): void;
}

export interface VirtualListProps<T> {
  readonly items: readonly T[];
  /** A stable key per row. */
  readonly getKey: (item: T, index: number) => string;
  readonly renderItem: (item: T, index: number) => ReactNode;
  /** A first guess of a row's height in px, before it is measured. Default 64. */
  readonly estimateSize?: number;
  /** Keep the view at the end while it is there and rows are added or grow. */
  readonly follow?: boolean;
  /** Called when the first row comes into view (for paging older rows). */
  readonly onReachStart?: () => void;
  /** Called when the list reaches or leaves its end (after a scroll, or rows changing). */
  readonly onAtEndChange?: (atEnd: boolean) => void;
  /** Receives the list's handle: `scrollToEnd()`, `isAtEnd()`, `element`. */
  readonly handleRef?: Ref<VirtualListHandle>;
  /** Rows rendered beyond the viewport on each side. Default 6. */
  readonly overscan?: number;
  /** The viewport's accessible name. */
  readonly label?: string;
  readonly className?: string;
  /**
   * The viewport size to assume before it is measured, so the first render already holds
   * rows. (In jsdom, which has no layout, tests also stub `clientHeight`.)
   */
  readonly initialRect?: { readonly width: number; readonly height: number };
  /** Rows shown when the viewport has no height: the newest this many. Default 200. */
  readonly flatLimit?: number;
  /** Leading rows kept in that plain list anyway (a "load earlier" row). Default 0. */
  readonly pinnedStart?: number;
  /**
   * The key of a row to keep in the page wherever the list is scrolled (the cursor's row,
   * which holds the focus). Read whenever the rows in view change.
   */
  readonly keepMounted?: () => string | null;
}

function distanceFromEnd(el: HTMLElement): number {
  return el.scrollHeight - el.scrollTop - el.clientHeight;
}

/**
 * The key function handed to the virtualiser: the same function for as long as the keys
 * are the same, so the measurements are not rebuilt on every update.
 */
export function useStableKeys<T>(
  items: readonly T[],
  getKey: (item: T, index: number) => string,
): (index: number) => string {
  const held = useRef<{ keys: string[]; fn: (index: number) => string } | null>(null);
  const keys = items.map((item, i) => getKey(item, i));
  const prev = held.current;
  if (
    prev !== null &&
    prev.keys.length === keys.length &&
    prev.keys.every((k, i) => k === keys[i])
  ) {
    return prev.fn;
  }
  const fn = (index: number) => keys[index] ?? String(index);
  held.current = { keys, fn };
  return fn;
}

/** True while the element has a height; false for a hidden or layout-less viewport. */
function useHasHeight(ref: { readonly current: HTMLElement | null }): boolean {
  const [has, setHas] = useState(true);
  useLayoutEffect(() => {
    const el = ref.current;
    if (el === null) return;
    const check = () => setHas(el.clientHeight > 0);
    check();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(check);
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref]);
  return has;
}

export function VirtualList<T>({
  items,
  getKey,
  renderItem,
  estimateSize = 64,
  follow = false,
  onReachStart,
  onAtEndChange,
  handleRef,
  overscan = 6,
  label,
  className,
  initialRect,
  flatLimit = FLAT_LIMIT,
  pinnedStart = 0,
  keepMounted,
}: VirtualListProps<T>) {
  const scroller = useRef<HTMLElement>(null);
  const hasHeight = useHasHeight(scroller);
  const atEnd = useRef(true);
  // Left the end from the keyboard (see `onKeyDown`): not at the end, however near, until
  // the view next moves down. `lastTop` tells which way a scroll went.
  const heldOff = useRef(false);
  const lastTop = useRef(0);
  const reported = useRef<boolean | null>(null);
  const report = useRef(onAtEndChange);
  report.current = onAtEndChange;

  const getItemKey = useStableKeys(items, getKey);
  const estimate = useCallback(() => estimateSize, [estimateSize]);
  const keyIndex = useRef<{ keysOf: (i: number) => string; map: Map<string, number> } | null>(null);
  /** The index of each key, rebuilt when the keys change. */
  const indexOfKey = (key: string): number => {
    let index = keyIndex.current;
    if (index === null || index.keysOf !== getItemKey) {
      const map = new Map<string, number>();
      for (let i = 0; i < items.length; i++) map.set(getItemKey(i), i);
      index = { keysOf: getItemKey, map };
      keyIndex.current = index;
    }
    return index.map.get(key) ?? -1;
  };
  const indexOfRef = useRef(indexOfKey);
  indexOfRef.current = indexOfKey;
  const keep = useRef(keepMounted);
  keep.current = keepMounted;
  // The rows near the view, and the kept row wherever it is.
  const rangeExtractor = useCallback((range: Range) => {
    const out = defaultRangeExtractor(range);
    const key = keep.current?.() ?? null;
    const at = key === null ? -1 : indexOfRef.current(key);
    if (at < 0 || at >= range.count || out.includes(at)) return out;
    out.push(at);
    return out.sort((a, b) => a - b);
  }, []);
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scroller.current,
    estimateSize: estimate,
    getItemKey,
    overscan,
    rangeExtractor,
    enabled: hasHeight,
    ...(initialRect !== undefined ? { initialRect: { ...initialRect } } : {}),
  });

  // Keeping the place, as a browser's scroll anchoring does: after each scroll and each
  // update, the measured rows at the top of the viewport and where they sit on screen. After
  // an update (rows added or removed above, rows above measured or grown), the first of
  // them still present is put back where it was. The virtualiser's own correction for rows
  // measured above the viewport is off, so the two never move the view twice.
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = () => false;
  const anchors = useRef<{ top: number; rows: [string, number][] } | null>(null);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el === null || !hasHeight) {
      anchors.current = null;
      return;
    }
    const held = anchors.current;
    virtualizer.getVirtualItems();
    // Only when the view has not moved since the rows were noted: a scroll the browser has
    // not reported yet is the person's, and is not undone.
    if (held !== null && held.top === el.scrollTop && !(follow && atEnd.current)) {
      for (const [key, offset] of held.rows) {
        const i = indexOfKey(key);
        const row = i < 0 ? undefined : virtualizer.measurementsCache[i];
        if (row === undefined) continue;
        const target = Math.max(0, row.start - offset);
        if (Math.abs(target - el.scrollTop) >= 1) {
          el.scrollTop = target;
          // Tell the virtualiser at once (a browser also fires its own event later).
          el.dispatchEvent(new Event("scroll"));
        }
        break;
      }
    }
    capture();
  });

  /** Notes the measured rows at the top of the viewport and where they sit. */
  function capture() {
    const el = scroller.current;
    if (el === null || !hasHeight) return;
    // Fresh positions: rows measured during this commit are not in the cache until the
    // virtualiser rebuilds it, which reading its items does.
    virtualizer.getVirtualItems();
    const cache = virtualizer.measurementsCache;
    const top = el.scrollTop;
    // The first row ending below the top (rows are in order).
    let lo = 0;
    let hi = cache.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if ((cache[mid]?.end ?? 0) <= top) lo = mid + 1;
      else hi = mid;
    }
    const rows: [string, number][] = [];
    for (let i = lo; i < cache.length && rows.length < 8; i++) {
      const r = cache[i];
      if (r === undefined || r.start >= top + el.clientHeight) break;
      // Only measured rows: an estimate would move once measured.
      if (virtualizer.itemSizeCache.has(r.key)) rows.push([String(r.key), r.start - top]);
    }
    anchors.current = { top, rows };
  }

  const setAtEnd = useCallback((now: boolean) => {
    atEnd.current = now;
    if (reported.current !== now) {
      reported.current = now;
      report.current?.(now);
    }
  }, []);

  const scrollToEnd = useCallback(() => {
    const el = scroller.current;
    if (el === null) return;
    heldOff.current = false;
    setAtEnd(true);
    el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight);
    // Browsers fire `scroll` for the change; say so at once, so the virtualiser renders the
    // last rows from the next update.
    el.dispatchEvent(new Event("scroll"));
  }, [setAtEnd]);

  const bounds = useRef<(index: number) => { start: number; end: number } | null>(() => null);
  bounds.current = (index) => {
    if (!hasHeight || scroller.current === null) return null;
    virtualizer.getVirtualItems();
    const row = virtualizer.measurementsCache[index];
    return row === undefined ? null : { start: row.start, end: row.end };
  };

  const revealIndex = useCallback(
    (index: number) => {
      const el = scroller.current;
      const row = bounds.current(index);
      if (el === null || row === null) return;
      const top = el.scrollTop;
      const height = el.clientHeight;
      let next = top;
      if (row.start < top) next = row.start;
      else if (row.end > top + height) next = Math.min(row.start, row.end - height);
      next = Math.max(0, Math.min(next, el.scrollHeight - height));
      if (Math.abs(next - top) < 1) return;
      if (el.scrollHeight - next - height >= AT_END_SLACK) {
        // Away from the end: stop following, as scrolling up from the keyboard does.
        heldOff.current = true;
        setAtEnd(false);
      }
      el.scrollTop = next;
      el.dispatchEvent(new Event("scroll"));
    },
    [setAtEnd],
  );

  useImperativeHandle(
    handleRef,
    () => ({
      scrollToEnd,
      isAtEnd: () => atEnd.current,
      get element() {
        return scroller.current;
      },
      indexOf: (key: string) => indexOfRef.current(key),
      rowBounds: (index: number) => bounds.current(index),
      revealIndex,
    }),
    [scrollToEnd, revealIndex],
  );

  const rows = hasHeight ? virtualizer.getVirtualItems() : [];
  const total = virtualizer.getTotalSize();

  const firstIndex = hasHeight ? rows[0]?.index : undefined;
  useEffect(() => {
    if (firstIndex === 0 && items.length > 0) onReachStart?.();
  }, [firstIndex, items.length, onReachStart]);

  // Following: stay at the end while there, as rows arrive and grow. The position is written
  // directly, not through the virtualiser's scroll commands: a command keeps steering for a
  // few frames, and a person scrolling up meanwhile was pulled back down.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs again when the rows or their total height change.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!follow || !atEnd.current || el === null || items.length === 0) return;
    if (distanceFromEnd(el) <= 1) return;
    el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight);
    if (hasHeight) el.dispatchEvent(new Event("scroll"));
  }, [follow, items, total, hasHeight]);

  // After each update: the list can reach the end without a scroll of its own (everything
  // fits, or it followed before the content's height caught up). Leaving the end is a
  // scroll, seen below.
  useEffect(() => {
    const el = scroller.current;
    if (el === null) return;
    if (!atEnd.current && !heldOff.current && distanceFromEnd(el) < AT_END_SLACK) setAtEnd(true);
    else if (reported.current === null) setAtEnd(atEnd.current);
  });

  const onScroll = () => {
    const el = scroller.current;
    if (el === null) return;
    if (el.scrollTop > lastTop.current) heldOff.current = false;
    lastTop.current = el.scrollTop;
    setAtEnd(!heldOff.current && distanceFromEnd(el) < AT_END_SLACK);
    capture();
  };

  // One press of the up arrow scrolls less than `AT_END_SLACK`: still "at the end" by
  // distance, so the next row would pull the view back down. Scrolling up from the keyboard
  // therefore leaves the end outright, as soon as the key is pressed (before the browser
  // scrolls, so a row arriving in between does not follow), until the view moves down again.
  // Only keys the browser scrolls this box with: not from a field, nor one a control in a
  // row handled itself.
  const onKeyDown = (e: React.KeyboardEvent<HTMLElement>) => {
    const el = scroller.current;
    if (el === null || e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    if (isTextField(e.target as Element)) return;
    const up =
      e.key === "ArrowUp" ||
      e.key === "PageUp" ||
      e.key === "Home" ||
      (e.key === " " && e.shiftKey);
    // At the top already: nothing will scroll, and nothing to leave.
    if (!up || el.scrollTop <= 0) return;
    // A box in a row that can scroll up itself (tool output) takes the key instead.
    for (let n = e.target as HTMLElement | null; n !== null && n !== el; n = n.parentElement) {
      if (n.scrollTop > 0 && n.scrollHeight > n.clientHeight) return;
    }
    heldOff.current = true;
    lastTop.current = el.scrollTop;
    setAtEnd(false);
  };

  let body: ReactNode;
  if (!hasHeight) {
    // No viewport to virtualise against: the newest rows, plainly, and the pinned ones.
    const start = Math.max(pinnedStart, items.length - flatLimit);
    const shown: number[] = [];
    for (let i = 0; i < Math.min(pinnedStart, items.length); i++) shown.push(i);
    for (let i = start; i < items.length; i++) shown.push(i);
    body = (
      <div data-flat="">
        {shown.map((i) => (
          <div key={getItemKey(i)} data-index={i}>
            {renderItem(items[i] as T, i)}
          </div>
        ))}
      </div>
    );
  } else {
    body = (
      <div style={{ height: total, position: "relative", width: "100%" }}>
        {rows.map((row) => (
          <div
            key={row.key}
            data-index={row.index}
            ref={virtualizer.measureElement}
            style={{
              position: "absolute",
              top: 0,
              left: 0,
              width: "100%",
              transform: `translateY(${row.start}px)`,
            }}
          >
            {renderItem(items[row.index] as T, row.index)}
          </div>
        ))}
      </div>
    );
  }

  return (
    <section
      ref={scroller}
      aria-label={label}
      className={cx("relative overflow-y-auto", SCROLL_FOCUS, className)}
      data-virtual={hasHeight ? "" : undefined}
      onScroll={onScroll}
      onKeyDown={onKeyDown}
      // The keyboard scrolls the list from here (arrows, Page Up and Down, Home, End): rows
      // of plain text have nothing else to focus.
      // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must be reachable.
      tabIndex={0}
    >
      {body}
    </section>
  );
}
