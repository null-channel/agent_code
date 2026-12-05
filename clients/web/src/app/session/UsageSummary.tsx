// The six usage numbers of a session, with the names and labels of docs/metrics.md. A
// number the agent does not report is a dash, never zero.
//
// A value cut short by its column is given in full by pointing at it (the row's `title`).
// For the keyboard, only such a row becomes a Tab stop, and while it has keyboard focus the
// full value shows in a line over the numbers: the rows that fit add no stops. That line
// lies over the composer, so it never takes a click.

import type { Usage } from "@agentcode/protocol";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { cx } from "../../common/components/cx";
import { formatUsage, USAGE_LABELS, USAGE_NOTES, type UsageView } from "../../common/format";
import { focusIsVisible } from "../../common/hooks/modality";

const EMPTY: Usage = {};

const ORDER: readonly (keyof UsageView)[] = [
  "tokens",
  "cost",
  "time",
  "turns",
  "changes",
  "context",
];

/**
 * On one line (the bottom line of the Vim keys): what matters at a glance first, because the
 * numbers that do not fit the window's width are left out whole, from the end.
 */
const INLINE_ORDER: readonly (keyof UsageView)[] = [
  "cost",
  "context",
  "tokens",
  "time",
  "changes",
  "turns",
];

/** The keys whose value does not fit its column. */
function cutKeys(list: HTMLElement): string {
  const out: string[] = [];
  for (const dd of list.querySelectorAll<HTMLElement>("dd[data-usage]")) {
    if (dd.scrollWidth > dd.clientWidth + 1) out.push(dd.dataset.usage ?? "");
  }
  return out.join(" ");
}

export function UsageSummary({
  usage,
  turns,
  inline = false,
}: {
  /** Session totals (members may be absent: not reported). */
  readonly usage: Usage | null;
  /** How many turns the session has had. */
  readonly turns: number;
  /** On one line, each label beside its value (in the bottom line of the Vim keys). */
  readonly inline?: boolean;
}) {
  const view = formatUsage(usage ?? EMPTY, turns);
  const hintId = useId();
  const list = useRef<HTMLDListElement>(null);
  const [cut, setCut] = useState("");
  const [focused, setFocused] = useState<keyof UsageView | null>(null);
  // After every render (the values change) and whenever the list is resized.
  useLayoutEffect(() => {
    if (list.current !== null) setCut(cutKeys(list.current));
  });
  useLayoutEffect(() => {
    const el = list.current;
    if (el === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setCut(cutKeys(el)));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const cutSet = new Set(cut.split(" "));
  const full = (key: keyof UsageView) =>
    key === "changes" ? `${view[key]}. ${USAGE_NOTES.files}` : view[key];

  return (
    <div className="relative">
      <dl
        ref={list}
        className={
          inline
            ? // One line high: a number that does not fit wraps below it, out of sight.
              "flex h-4 min-w-0 flex-wrap items-baseline justify-end gap-x-3 gap-y-4 overflow-hidden text-xs"
            : "grid grid-cols-2 gap-x-4 gap-y-1 text-xs sm:grid-cols-3 lg:grid-cols-6"
        }
        aria-label="Usage"
      >
        {(inline ? INLINE_ORDER : ORDER).map((key) => {
          const isCut = cutSet.has(key);
          return (
            <div
              key={key}
              className={cx(
                "min-w-0",
                inline && "flex shrink-0 items-baseline gap-1 whitespace-nowrap",
                isCut &&
                  "rounded focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent",
              )}
              title={full(key)}
              {...(isCut
                ? {
                    tabIndex: 0,
                    "aria-describedby": hintId,
                    // Keyboard focus only: a click (the row is focusable) has the `title`.
                    onFocus: (e: React.FocusEvent<HTMLElement>) => {
                      if (focusIsVisible(e.currentTarget)) setFocused(key);
                    },
                    onBlur: () => setFocused(null),
                  }
                : {})}
            >
              <dt className="text-muted">{USAGE_LABELS[key]}</dt>
              <dd className="truncate font-medium" data-usage={key}>
                {view[key]}
              </dd>
            </div>
          );
        })}
      </dl>
      <p
        id={hintId}
        role="tooltip"
        hidden={focused === null || !cutSet.has(focused)}
        className="pointer-events-none absolute bottom-full left-0 z-50 mb-1 max-w-full rounded bg-fg px-2 py-1 text-xs break-words text-bg shadow"
        data-usage-full=""
      >
        {focused !== null ? `${USAGE_LABELS[focused]}: ${full(focused)}` : ""}
      </p>
    </div>
  );
}
