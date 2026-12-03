// A dropdown menu: a button that opens a list of actions. Arrow keys move between items,
// Escape or a click outside closes it.

import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { Icon, type IconName } from "../icons/icons";
import { cx } from "./cx";

export interface MenuItem {
  readonly id: string;
  readonly label: string;
  readonly icon?: IconName;
  readonly disabled?: boolean;
  /** Marks the item as the current choice. */
  readonly checked?: boolean;
  readonly danger?: boolean;
  readonly onSelect: () => void;
}

export interface MenuProps {
  /** The trigger's content. */
  readonly label: ReactNode;
  /** The trigger's accessible name when `label` is not text. */
  readonly ariaLabel?: string;
  readonly items: readonly (MenuItem | "separator")[];
  readonly align?: "start" | "end";
  readonly triggerClassName?: string;
}

export function Menu({ label, ariaLabel, items, align = "start", triggerClassName }: MenuProps) {
  const [open, setOpen] = useState(false);
  const menuId = useId();
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (root.current !== null && !root.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    list.current?.querySelector<HTMLElement>('[role^="menuitem"]:not([disabled])')?.focus();
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const els = Array.from(
      list.current?.querySelectorAll<HTMLElement>('[role^="menuitem"]:not([disabled])') ?? [],
    );
    const i = els.indexOf(document.activeElement as HTMLElement);
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      els[(i + 1) % els.length]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      els[(i - 1 + els.length) % els.length]?.focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      els[0]?.focus();
    } else if (e.key === "End") {
      e.preventDefault();
      els[els.length - 1]?.focus();
    }
  };

  return (
    <div ref={root} className="relative inline-block">
      <button
        ref={trigger}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        aria-label={ariaLabel}
        className={triggerClassName}
        onClick={() => setOpen((v) => !v)}
      >
        {label}
      </button>
      {open ? (
        <div
          ref={list}
          id={menuId}
          role="menu"
          tabIndex={-1}
          onKeyDown={onKeyDown}
          className={cx(
            "absolute z-40 mt-1 min-w-48 rounded-md border border-line bg-surface py-1 shadow-lg",
            align === "end" ? "right-0" : "left-0",
          )}
        >
          {items.map((item, index) =>
            item === "separator" ? (
              // biome-ignore lint/suspicious/noArrayIndexKey: separators have no identity.
              <hr key={`sep-${index}`} className="my-1 border-line" />
            ) : (
              <MenuEntry key={item.id} item={item} onDone={() => setOpen(false)} />
            ),
          )}
        </div>
      ) : null}
    </div>
  );
}

function MenuEntry({ item, onDone }: { readonly item: MenuItem; readonly onDone: () => void }) {
  const className = cx(
    "flex w-full items-center gap-2 px-3 py-1.5 text-left text-sm hover:bg-raised focus:bg-raised focus:outline-none disabled:opacity-50",
    item.danger === true && "text-danger",
  );
  const onClick = () => {
    onDone();
    item.onSelect();
  };
  const content = (
    <>
      {item.icon !== undefined ? <Icon name={item.icon} /> : null}
      <span className="flex-1 truncate">{item.label}</span>
      {item.checked === true ? <Icon name="check" /> : null}
    </>
  );
  if (item.checked === undefined) {
    return (
      <button
        type="button"
        role="menuitem"
        disabled={item.disabled}
        className={className}
        onClick={onClick}
      >
        {content}
      </button>
    );
  }
  return (
    <button
      type="button"
      role="menuitemradio"
      aria-checked={item.checked}
      disabled={item.disabled}
      className={className}
      onClick={onClick}
    >
      {content}
    </button>
  );
}
