// A dropdown menu: a button that opens a list of actions. The down (or up) arrow on the
// button opens it too; arrow keys move between items (with the Vim keys on, Ctrl-j Ctrl-k and
// Ctrl-n Ctrl-p as well). Escape, Tab or a click outside closes
// it. Choosing an item puts the focus back on the button first, so a dialog the item opens
// returns the focus there when it closes.

import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { useKeysEnabled } from "../hooks/keys";
import { pickerStep } from "../hooks/picker";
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
  readonly above?: boolean;
  readonly triggerClassName?: string;
}

export function Menu({
  label,
  ariaLabel,
  items,
  align = "start",
  above,
  triggerClassName,
}: MenuProps) {
  const [open, setOpen] = useState(false);
  // Which item takes the focus when the list opens: the first, or the last (up arrow).
  const [start, setStart] = useState<"first" | "last">("first");
  const menuId = useId();
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const vimKeys = useKeysEnabled();

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (root.current !== null && !root.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    const els = list.current?.querySelectorAll<HTMLElement>('[role^="menuitem"]:not([disabled])');
    (start === "last" ? els?.[els.length - 1] : els?.[0])?.focus();
    return () => document.removeEventListener("mousedown", onDown);
  }, [open, start]);

  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const els = Array.from(
      list.current?.querySelectorAll<HTMLElement>('[role^="menuitem"]:not([disabled])') ?? [],
    );
    const i = els.indexOf(document.activeElement as HTMLElement);
    const step = pickerStep(e, vimKeys);
    if (e.key === "Escape") {
      // Handled: a dialog or drawer around the menu stays open (see focus-trap.ts).
      e.preventDefault();
      close();
    } else if (e.key === "Tab") {
      // The focus moves on from the button, as if the menu had not been opened: the browser
      // moves it from there. Inside a focus trap, the trap has already moved it from the
      // button (wrapping round when the button is its last stop); it stays where it went.
      if (!e.defaultPrevented) trigger.current?.focus();
      setOpen(false);
    } else if (step === 1) {
      e.preventDefault();
      els[(i + 1) % els.length]?.focus();
    } else if (step === -1) {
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
        onClick={() => {
          setStart("first");
          setOpen((v) => !v);
        }}
        onKeyDown={(e) => {
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
          e.preventDefault();
          setStart(e.key === "ArrowUp" ? "last" : "first");
          setOpen(true);
        }}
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
            above ? "bottom-full mb-1" : "mt-1",
            "absolute z-40 min-w-48 rounded-md border border-line bg-surface py-1 shadow-lg",
            align === "end" ? "right-0" : "left-0",
          )}
        >
          {items.map((item, index) =>
            item === "separator" ? (
              // biome-ignore lint/suspicious/noArrayIndexKey: separators have no identity.
              <hr key={`sep-${index}`} className="my-1 border-line" />
            ) : (
              <MenuEntry key={item.id} item={item} onDone={close} />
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
