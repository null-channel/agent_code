// Rows of the Projects page for the Vim keys (docs/keyboard.md 3.9): each row wraps one
// control (a project's link, its trust buttons, Archive), so `j` and `k` go from control to
// control, and Enter and Space press the row's control. The rows belong to the pane around
// the page; the page marks no pane of its own.

import type { ReactNode } from "react";
import { cx, SCROLL_FOCUS } from "../../common";
import { defineKeys, type KeyContext, rowAttrs, useKeys } from "../../common/hooks/keys";

export const PROJECTS_PAGE_KEYS = defineKeys({
  section: "Settings: projects",
  keys: {
    "<CR>": "Press the row's button or open its link",
    "<Space>": "Press the row's button",
  },
});

const PROJECT_ROW = "data-projects-row";

export function ControlRow({
  id,
  className,
  children,
}: {
  readonly id: string;
  readonly className?: string;
  readonly children: ReactNode;
}) {
  return (
    <span
      className={cx("inline-flex rounded-md", SCROLL_FOCUS, className)}
      {...rowAttrs(id)}
      {...{ [PROJECT_ROW]: "" }}
    >
      {children}
    </span>
  );
}

function press(ctx: KeyContext): boolean {
  const row = ctx.row;
  if (row === null || ctx.target !== row || !row.hasAttribute(PROJECT_ROW)) return false;
  const control = row.querySelector<HTMLElement>("button, a[href]");
  if (control === null) return false;
  control.click();
  return true;
}

/** Binds Enter and Space on the page's rows. */
export function useControlRows(): void {
  useKeys(PROJECTS_PAGE_KEYS, { keys: { "<CR>": press, "<Space>": press } });
}
