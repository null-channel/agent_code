// The list under the prompt while completing a `/command` or an `@file`. The prompt keeps
// the focus; it points at the active option with `aria-activedescendant`, and the list
// scrolls to keep that option in view as the arrow keys move it.

import { useEffect, useRef } from "react";
import { cx } from "../../common";
import type { CompletionOption, CompletionState } from "./completion";

export function optionDomId(listId: string, index: number): string {
  return `${listId}-opt-${index}`;
}

export function CompletionList({
  id,
  state,
  active,
  label,
  onPick,
  onHover,
}: {
  readonly id: string;
  readonly state: CompletionState;
  readonly active: number;
  readonly label: string;
  readonly onPick: (option: CompletionOption) => void;
  readonly onHover: (index: number) => void;
}) {
  const list = useRef<HTMLDivElement>(null);
  const count = state.options.length;
  useEffect(() => {
    if (count === 0) return;
    const option = list.current?.querySelector<HTMLElement>(
      `#${CSS.escape(optionDomId(id, active))}`,
    );
    option?.scrollIntoView?.({ block: "nearest" });
  }, [active, id, count]);
  return (
    <div className="absolute bottom-full left-0 z-20 mb-1 w-full max-w-xl rounded-md border border-line bg-surface shadow-lg">
      {state.options.length > 0 ? (
        <div
          ref={list}
          id={id}
          role="listbox"
          aria-label={label}
          className="max-h-64 overflow-y-auto py-1"
        >
          {state.options.map((o, i) => (
            <div
              key={o.id}
              tabIndex={-1}
              id={optionDomId(id, i)}
              role="option"
              aria-selected={i === active}
              className={cx(
                "flex cursor-pointer items-baseline gap-2 px-3 py-1 text-sm",
                i === active ? "bg-raised" : "",
              )}
              // Mouse down, not click: the prompt must keep its focus and caret.
              onMouseDown={(e) => {
                e.preventDefault();
                onPick(o);
              }}
              onMouseEnter={() => onHover(i)}
            >
              <span className="font-mono">{o.label}</span>
              {o.detail !== undefined ? (
                <span className="truncate text-xs text-muted">{o.detail}</span>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}
      {state.note !== null ? (
        <p className="px-3 py-1.5 text-xs text-muted" role="status">
          {state.note}
        </p>
      ) : null}
    </div>
  );
}
