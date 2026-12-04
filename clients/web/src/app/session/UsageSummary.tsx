// The six usage numbers of a session, with the names and labels of docs/metrics.md. A
// number the agent does not report is a dash, never zero.

import type { Usage } from "@agentcode/protocol";
import { formatUsage, USAGE_LABELS, USAGE_NOTES, type UsageView } from "../../common/format";

const EMPTY: Usage = {};

const ORDER: readonly (keyof UsageView)[] = [
  "tokens",
  "cost",
  "time",
  "turns",
  "changes",
  "context",
];

export function UsageSummary({
  usage,
  turns,
}: {
  /** Session totals (members may be absent: not reported). */
  readonly usage: Usage | null;
  /** How many turns the session has had. */
  readonly turns: number;
}) {
  const view = formatUsage(usage ?? EMPTY, turns);
  return (
    <dl
      className="grid grid-cols-2 gap-x-4 gap-y-1 text-xs sm:grid-cols-3 lg:grid-cols-6"
      aria-label="Usage"
    >
      {ORDER.map((key) => (
        <div
          key={key}
          className="min-w-0"
          // A value cut short by its column is readable in full by pointing at it.
          title={key === "changes" ? `${view[key]}. ${USAGE_NOTES.files}` : view[key]}
        >
          <dt className="text-muted">{USAGE_LABELS[key]}</dt>
          <dd className="truncate font-medium" data-usage={key}>
            {view[key]}
          </dd>
        </div>
      ))}
    </dl>
  );
}
