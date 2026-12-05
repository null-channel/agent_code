// A table of usage totals: one row per group and the total, the six numbers in the
// columns. Each group's name is a button that opens the turns behind it. For the Vim keys the
// table is a pane and each line a row (Enter on a group's row presses its button).

import type { UsageGroup } from "@agentcode/protocol";
import { cx, formatUsage, SCROLL_FOCUS, ScrollArea, USAGE_LABELS } from "../../../common";
import { activateAttrs, paneAttrs, rowAttrs } from "../../../common/hooks/keys";
import { USAGE_ORDER, UsageCell } from "../shared/ui";
import { TOTALS_PANE } from "./usage-keys";

/** The total's row id: Enter on it shows the turns behind the total. */
export const TOTAL_ROW = "usage-total";

export function UsageTable({
  heading,
  groups,
  total,
  nameOf,
  open,
  onOpen,
}: {
  /** The first column's heading: Day, Agent, Model, Project. */
  readonly heading: string;
  readonly groups: readonly UsageGroup[];
  readonly total: UsageGroup;
  /** The display name of a group. */
  readonly nameOf: (g: UsageGroup) => string;
  /** The key of the group whose turns are open, if any. */
  readonly open: string | null;
  /** Opens a group's turns; absent when they cannot be listed. */
  readonly onOpen: ((g: UsageGroup) => void) | null;
}) {
  return (
    <ScrollArea
      label={`Usage by ${heading.toLowerCase()}`}
      className="overflow-x-auto rounded-md border border-line"
      {...paneAttrs(TOTALS_PANE)}
    >
      <table className="w-full text-left text-sm" aria-label={`Usage by ${heading.toLowerCase()}`}>
        <thead className="bg-raised text-xs text-muted">
          <tr>
            <th scope="col" className="px-3 py-2 font-medium">
              {heading}
            </th>
            {USAGE_ORDER.map((c) => (
              <th key={c} scope="col" className="px-3 py-2 font-medium whitespace-nowrap">
                {USAGE_LABELS[c]}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {groups.map((g) => {
            const view = formatUsage(g.usage, g.turns);
            const name = nameOf(g);
            return (
              <tr
                key={g.key}
                data-group={g.key}
                className={cx(
                  "border-t border-line align-top",
                  open === g.key && "bg-raised",
                  SCROLL_FOCUS,
                )}
                {...rowAttrs(`group:${g.key}`)}
              >
                <th scope="row" className="px-3 py-2 font-medium">
                  {onOpen !== null ? (
                    <button
                      type="button"
                      {...activateAttrs}
                      className="text-left text-accent hover:underline"
                      aria-expanded={open === g.key}
                      aria-label={`${name}: show the turns`}
                      onClick={() => onOpen(g)}
                    >
                      {name}
                    </button>
                  ) : (
                    name
                  )}
                </th>
                {USAGE_ORDER.map((c) => (
                  <td key={c} className="px-3 py-2" data-usage={c}>
                    <UsageCell usage={g.usage} view={view} name={c} />
                  </td>
                ))}
              </tr>
            );
          })}
          {groups.length === 0 ? (
            <tr className="border-t border-line">
              <td colSpan={USAGE_ORDER.length + 1} className="px-3 py-2 text-muted">
                No usage in this period.
              </td>
            </tr>
          ) : null}
        </tbody>
        <tfoot>
          <TotalRow total={total} />
        </tfoot>
      </table>
    </ScrollArea>
  );
}

function TotalRow({ total }: { readonly total: UsageGroup }) {
  const view = formatUsage(total.usage, total.turns);
  return (
    <tr
      className={cx("border-t-2 border-line font-medium", SCROLL_FOCUS)}
      data-group="total"
      {...rowAttrs(TOTAL_ROW)}
    >
      <th scope="row" className="px-3 py-2">
        Total
      </th>
      {USAGE_ORDER.map((c) => (
        <td key={c} className="px-3 py-2" data-usage={c}>
          <UsageCell usage={total.usage} view={view} name={c} />
        </td>
      ))}
    </tr>
  );
}
