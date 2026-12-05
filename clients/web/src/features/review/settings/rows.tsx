// Rows of a settings page for the Vim keys (docs/keyboard.md 3.9): each row wraps one
// control, so `j` and `k` go from control to control without putting the caret in a field;
// `i` types into the row's field, Enter and Space act on the control. A row belongs to the
// pane around the page (the main area, or the settings page's own pane); it marks no pane.
//
// The control a row acts on is marked with `activateAttrs`: Enter and Space click it, or
// put the focus in it when it is a field or a list (`field`).

import type { ReactNode } from "react";
import { cx, SCROLL_FOCUS } from "../../../common";
import { KEY_ATTRS, type KeyContext, rowAttrs, useKeys } from "../../../common/hooks/keys";
import { SETTINGS_PAGE_KEYS } from "../keys";

/** On a settings row. */
const SETTING_ROW = "data-setting-row";

/** The focus ring of a row. */
export const ROW_FOCUS = cx("rounded-md", SCROLL_FOCUS);

/** Marks an element of the page's own as a settings row (`SettingRow` wraps one). */
export function settingRowAttrs(id: string, copy?: string): Record<string, string> {
  return { ...rowAttrs(id, copy !== undefined ? { copy } : {}), [SETTING_ROW]: "" };
}

export function SettingRow({
  id,
  copy,
  className,
  inline = false,
  children,
}: {
  /** Stable among the page's rows. */
  readonly id: string;
  /** What `yy` copies; default the row's text. */
  readonly copy?: string;
  readonly className?: string;
  /** Drawn inline, around a button in a row of buttons. */
  readonly inline?: boolean;
  readonly children: ReactNode;
}) {
  const attrs = settingRowAttrs(id, copy);
  const cls = cx(ROW_FOCUS, className);
  return inline ? (
    <span className={cx("inline-flex", cls)} {...attrs}>
      {children}
    </span>
  ) : (
    <div className={cls} {...attrs}>
      {children}
    </div>
  );
}

/** The row's control: a field or list takes the focus, anything else is clicked. */
function act(ctx: KeyContext, enter: boolean): boolean {
  const row = ctx.row;
  if (row === null || ctx.target !== row || !row.hasAttribute(SETTING_ROW)) return false;
  const control = row.querySelector<HTMLElement>(`[${KEY_ATTRS.activate}]`);
  if (control === null) return false;
  const takesFocus =
    control instanceof HTMLSelectElement ||
    (control instanceof HTMLInputElement && !["checkbox", "radio"].includes(control.type)) ||
    control instanceof HTMLTextAreaElement;
  if (takesFocus) {
    control.focus();
    return true;
  }
  // Enter on any other row is the engine's: it clicks the same control.
  if (enter) return false;
  control.click();
  return true;
}

/** Binds Enter and Space on the page's rows. Call once in each settings page. */
export function useSettingRows(): void {
  useKeys(SETTINGS_PAGE_KEYS, {
    keys: {
      "<CR>": (ctx) => act(ctx, true),
      "<Space>": (ctx) => act(ctx, false),
    },
  });
}
