// A virtualised list of rows with measured, variable heights (on @tanstack/react-virtual).
// Only the rows near the viewport mount. Built for the timeline: it can follow the end of
// the list while new rows arrive, and asks for older rows when scrolled to the top.

import { useVirtualizer } from "@tanstack/react-virtual";
import { type ReactNode, useEffect, useRef } from "react";
import { cx } from "./cx";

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
}

export function VirtualList<T>({
  items,
  getKey,
  renderItem,
  estimateSize = 64,
  follow = false,
  onReachStart,
  overscan = 6,
  label,
  className,
  initialRect,
}: VirtualListProps<T>) {
  const scroller = useRef<HTMLElement>(null);
  const atEnd = useRef(true);
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => estimateSize,
    getItemKey: (i) => getKey(items[i] as T, i),
    overscan,
    ...(initialRect !== undefined ? { initialRect: { ...initialRect } } : {}),
  });
  const rows = virtualizer.getVirtualItems();
  const total = virtualizer.getTotalSize();

  const firstIndex = rows[0]?.index;
  useEffect(() => {
    if (firstIndex === 0 && items.length > 0) onReachStart?.();
  }, [firstIndex, items.length, onReachStart]);

  useEffect(() => {
    if (follow && atEnd.current && items.length > 0 && total > 0) {
      virtualizer.scrollToIndex(items.length - 1, { align: "end" });
    }
  }, [follow, items.length, total, virtualizer]);

  return (
    <section
      ref={scroller}
      aria-label={label}
      className={cx("relative overflow-y-auto", className)}
      onScroll={(e) => {
        const el = e.currentTarget;
        atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
      }}
    >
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
    </section>
  );
}
