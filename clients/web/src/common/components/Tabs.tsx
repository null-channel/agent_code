// Tabs: a tab list with arrow-key navigation. The caller renders the selected panel inside
// `TabPanel`, so hidden panels do not mount.

import { type ReactNode, useId, useRef } from "react";
import { cx } from "./cx";

export interface TabItem {
  readonly id: string;
  readonly label: ReactNode;
}

export interface TabsProps {
  readonly tabs: readonly TabItem[];
  readonly selected: string;
  readonly onSelect: (id: string) => void;
  /** The tab list's accessible name. */
  readonly label: string;
  readonly className?: string;
  /** Element ids are derived from this; pass the same to `TabPanel`. */
  readonly idBase?: string;
}

export function tabId(base: string, id: string): string {
  return `${base}-tab-${id}`;
}

export function panelId(base: string, id: string): string {
  return `${base}-panel-${id}`;
}

export function Tabs({ tabs, selected, onSelect, label, className, idBase }: TabsProps) {
  const fallback = useId();
  const base = idBase ?? fallback;
  const list = useRef<HTMLDivElement>(null);

  const onKeyDown = (e: React.KeyboardEvent) => {
    const i = tabs.findIndex((t) => t.id === selected);
    let next = -1;
    if (e.key === "ArrowRight") next = (i + 1) % tabs.length;
    else if (e.key === "ArrowLeft") next = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = tabs.length - 1;
    if (next < 0) return;
    e.preventDefault();
    const t = tabs[next];
    if (t === undefined) return;
    onSelect(t.id);
    list.current?.querySelector<HTMLElement>(`#${CSS.escape(tabId(base, t.id))}`)?.focus();
  };

  return (
    <div
      ref={list}
      role="tablist"
      aria-label={label}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      className={cx("flex gap-1 overflow-x-auto", className)}
    >
      {tabs.map((t) => {
        const isSelected = t.id === selected;
        return (
          <button
            key={t.id}
            id={tabId(base, t.id)}
            type="button"
            role="tab"
            aria-selected={isSelected}
            aria-controls={panelId(base, t.id)}
            tabIndex={isSelected ? 0 : -1}
            onClick={() => onSelect(t.id)}
            className={cx(
              "border-b-2 px-3 py-2 text-sm whitespace-nowrap",
              isSelected
                ? "border-accent font-medium text-fg"
                : "border-transparent text-muted hover:text-fg",
            )}
          >
            {t.label}
          </button>
        );
      })}
    </div>
  );
}

export function TabPanel({
  idBase,
  id,
  children,
  className,
}: {
  readonly idBase: string;
  readonly id: string;
  readonly children: ReactNode;
  readonly className?: string;
}) {
  return (
    <div
      role="tabpanel"
      id={panelId(idBase, id)}
      aria-labelledby={tabId(idBase, id)}
      className={className}
    >
      {children}
    </div>
  );
}
