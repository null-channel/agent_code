// The Vim keys of the usage page and the session's Usage tab (docs/keyboard.md 3.8), the
// plugin's keys for its usage window: Enter shows the turns behind the total under the
// cursor, `-` closes them, `R` reloads. Rows are the tables' rows; the totals and the turns
// are two panes.

import { useKeys } from "../../../common/hooks/keys";
import { USAGE_KEYS } from "../keys";

/** The totals table's pane, and the turns panel's. */
export const TOTALS_PANE = "usage-totals";
export const TURNS_PANE = "usage-turns";

/** A row's id (`data-keys-row`), or null. */
export function rowIdOf(row: HTMLElement | null): string | null {
  return row?.getAttribute("data-keys-row") ?? null;
}

export function useUsageKeys(handlers: {
  /** Enter on the row with this id; false to leave it to the row's own action. */
  readonly open: (rowId: string, row: HTMLElement) => boolean;
  /** Closes the turns; false when none are shown. */
  readonly close: () => boolean;
  readonly reload: () => boolean;
}): void {
  useKeys(USAGE_KEYS, {
    keys: {
      "<CR>": ({ row }) => {
        const id = rowIdOf(row);
        return id !== null && row !== null && handlers.open(id, row);
      },
      "-": () => handlers.close(),
      R: { run: () => handlers.reload() },
    },
  });
}
