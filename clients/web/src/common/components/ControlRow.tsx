// A row around one control of a form or a settings page, for the Vim keys (docs/keyboard.md
// 3.9): `j` and `k` move from row to row, so from control to control, and never put the
// caret in a field; `i` types into the row's field (the engine's); Enter and Space on the row
// act on its control: a button, link, checkbox or radio is clicked, a field or a select gets
// the focus. The control inside keeps its own Tab stop and keys. With the Vim keys off the
// row is never focused and changes nothing.

import type { KeyboardEvent, ReactNode } from "react";
import { isTextField } from "../hooks/focus";
import { KEY_ATTRS, rowAttrs } from "../hooks/keys";

const CONTROLS = "button, a[href], input, select, textarea, summary";

/** The control a row acts on: the one marked `activateAttrs`, else the first. */
export function rowControl(row: HTMLElement): HTMLElement | null {
  const marked = row.querySelector<HTMLElement>(`[${KEY_ATTRS.activate}]`);
  if (marked !== null) return marked;
  for (const el of row.querySelectorAll<HTMLElement>(CONTROLS)) {
    if (!el.matches(":disabled")) return el;
  }
  return null;
}

/** Enter or Space on the row itself: acts on its control. */
export function onControlRowKey(e: KeyboardEvent<HTMLElement>): void {
  if (e.target !== e.currentTarget || e.defaultPrevented) return;
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  if (e.key !== "Enter" && e.key !== " ") return;
  const control = rowControl(e.currentTarget);
  if (control === null) return;
  e.preventDefault();
  if (isTextField(control) || control instanceof HTMLSelectElement) control.focus();
  else control.click();
}

export interface ControlRowProps {
  /** The row's id, stable while the page shows it. */
  readonly id: string;
  readonly className?: string;
  /** What `yy` copies (default: the row's text). */
  readonly copy?: string;
  readonly children?: ReactNode;
}

export function ControlRow({ id, className, copy, children }: ControlRowProps) {
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the row is focused only by the Vim keys, which make it focusable; its control keeps its own keys.
    <div
      {...rowAttrs(id, copy !== undefined ? { copy } : {})}
      className={className}
      onKeyDown={onControlRowKey}
    >
      {children}
    </div>
  );
}
