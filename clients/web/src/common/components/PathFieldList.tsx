// The directory field's suggestions. The list takes room in the flow under the field, not a
// popup over the page: the add-project forms sit in dialogs whose body scrolls, and a popup
// positioned inside a scrolling box is cut off at its edge. It has a height limit of its own
// (lower on a short window) and scrolls inside; the dialog body scrolls around it, so all of
// it can be reached on a phone and in a short window. Long names wrap instead of widening the
// dialog. The field keeps the focus throughout (`aria-activedescendant`).

import type { DirectoryEntry } from "@agentcode/protocol";
import { useEffect, useRef } from "react";
import { cx } from "./cx";
import { withoutSlash } from "./PathFieldText";

export function pathOptionId(listId: string, index: number): string {
  return `${listId}-opt-${index}`;
}

export interface PathFieldListProps {
  readonly id: string;
  readonly label: string;
  readonly entries: readonly DirectoryEntry[];
  /** The highlighted entry's index, or -1. */
  readonly active: number;
  readonly truncated: boolean;
  /** Paths (without a trailing `/`) that are already projects. */
  readonly projects: ReadonlySet<string>;
  readonly onTake: (entry: DirectoryEntry) => void;
}

export function PathFieldList({
  id,
  label,
  entries,
  active,
  truncated,
  projects,
  onTake,
}: PathFieldListProps) {
  const box = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // The list in view when it appears: the dialog body scrolls to show it below the field.
  useEffect(() => {
    box.current?.scrollIntoView?.({ block: "nearest" });
  }, []);
  // The highlighted entry in view as the arrow keys move it.
  useEffect(() => {
    if (active < 0) return;
    const option = list.current?.querySelector<HTMLElement>(
      `#${CSS.escape(pathOptionId(id, active))}`,
    );
    option?.scrollIntoView?.({ block: "nearest" });
  }, [active, id]);
  return (
    <div
      ref={box}
      className="min-w-0 rounded-md border border-line bg-surface shadow-sm"
      data-testid="path-suggestions"
    >
      <div
        ref={list}
        id={id}
        role="listbox"
        aria-label={label}
        className="max-h-48 overflow-y-auto overscroll-contain py-1 short:max-h-32"
      >
        {entries.map((entry, i) => (
          // biome-ignore lint/a11y/useKeyWithClickEvents: the keys are the field's (arrows, Enter, Tab); an option never has the focus.
          <div
            key={entry.path}
            id={pathOptionId(id, i)}
            role="option"
            tabIndex={-1}
            aria-selected={i === active}
            className={cx(
              "flex min-w-0 cursor-pointer items-baseline gap-2 px-3 py-1 text-sm",
              i === active ? "bg-raised" : "hover:bg-raised",
            )}
            // Mouse down, not click, decides the focus: the field keeps it and its caret.
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => onTake(entry)}
          >
            <span className="min-w-0 break-all font-mono">{entry.name}/</span>
            {entry.git ? (
              <span className="shrink-0 rounded border border-line px-1 text-xs text-muted">
                git
              </span>
            ) : null}
            {projects.has(withoutSlash(entry.path)) ? (
              <span className="shrink-0 text-xs text-muted">already a project</span>
            ) : null}
          </div>
        ))}
      </div>
      {truncated ? (
        <p className="border-t border-line px-3 py-1 text-xs text-muted">
          More directories match: keep typing.
        </p>
      ) : null}
    </div>
  );
}
