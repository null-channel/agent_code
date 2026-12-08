// The sidebar's keys (docs/keyboard.md 3.6). Its rows are each project's heading, each
// session, then Add project, the features' entries and Settings; the list keys move over
// them. Here: `l` opens the session or the project's page under the cursor (Enter does it
// too, as on any row), `/` goes to the search box, and `zo` `zc` unfold and fold the project
// under the cursor. They are live while the focus is in the sidebar: the column on a wide
// window, the drawer on a narrow one. In the drawer the key towards the main area closes it:
// `l` on a row that opens nothing with the sidebar on the left, `h` with it on the right.

import { type RefObject, useLayoutEffect, useMemo } from "react";
import { defineKeys, KEY_ATTRS, useKeys } from "../../common/hooks/keys";

export const SIDEBAR_KEYS = defineKeys({
  section: "Sidebar",
  keys: {
    gb: "Show or hide the project sidebar",
    l: "Open the session; on a project, its page",
    h: "On a narrow window with the sidebar on the right: close it",
    "/": "Search the sessions",
    zo: "Unfold the project",
    zc: "Fold the project",
  },
});

/** The fold button of the project the row belongs to (its heading or one of its sessions). */
function foldOf(row: HTMLElement): HTMLButtonElement | null {
  const section = row.closest<HTMLElement>("[data-project-section]");
  return section?.querySelector<HTMLButtonElement>("button[aria-expanded]") ?? null;
}

/** The heading row of the project `row` belongs to. */
function headingOf(row: HTMLElement): HTMLElement | null {
  const section = row.closest<HTMLElement>("[data-project-section]");
  return section?.querySelector<HTMLElement>(`[${KEY_ATTRS.row}^="project:"]`) ?? null;
}

/**
 * Binds the sidebar's keys for the sidebar drawn in `root`. They are scoped to the element
 * around it: the frame's sidebar column, or the drawer's panel. In the drawer that panel is
 * also marked as the sidebar's pane, so the list keys work there as in the column; `onClose`
 * closes the drawer (the key towards the main area: `l` on a row that opens nothing with the
 * sidebar on the left, `h` with it on the right).
 */
export function useSidebarKeys(
  root: RefObject<HTMLElement | null>,
  search: RefObject<HTMLInputElement | null>,
  onClose: (() => void) | undefined,
  side: "left" | "right",
): void {
  const drawer = onClose !== undefined;
  // KEYS: the frame marks only the column as the `sidebar` pane; the drawer's panel (the
  // frame's element too) is marked from here while a sidebar is drawn in it.
  useLayoutEffect(() => {
    const panel = root.current?.parentElement;
    if (!drawer || panel == null || panel.hasAttribute(KEY_ATTRS.pane)) return;
    panel.setAttribute(KEY_ATTRS.pane, "sidebar");
    return () => panel.removeAttribute(KEY_ATTRS.pane);
  }, [root, drawer]);

  const scope = useMemo(
    () => ({
      get current(): HTMLElement | null {
        return root.current?.parentElement ?? null;
      },
    }),
    [root],
  );

  useKeys(
    SIDEBAR_KEYS,
    {
      keys: {
        gb: { when: () => drawer, run: () => onClose?.() },
        l: ({ row }) => {
          const link = row?.querySelector<HTMLElement>("a[href]") ?? null;
          if (link !== null) {
            link.click();
            return true;
          }
          if (!drawer || side !== "left") return false;
          onClose?.();
          return true;
        },
        h: {
          when: () => drawer && side === "right",
          run: () => onClose?.(),
        },
        "/": () => {
          search.current?.focus();
        },
        zo: ({ row, say }) => {
          const fold = row === null ? null : foldOf(row);
          if (fold === null) return say("Not on a project");
          if (fold.disabled) return say("Showing what matches the search");
          if (fold.getAttribute("aria-expanded") !== "true") fold.click();
        },
        zc: ({ row, say }) => {
          const fold = row === null ? null : foldOf(row);
          if (row === null || fold === null) return say("Not on a project");
          if (fold.disabled) return say("Showing what matches the search");
          if (fold.getAttribute("aria-expanded") !== "true") return;
          // The cursor goes to the heading first: the sessions it was on are about to go.
          const heading = headingOf(row);
          if (heading !== null && heading !== row) heading.focus({ preventScroll: true });
          fold.click();
        },
      },
    },
    { scope },
  );
}
