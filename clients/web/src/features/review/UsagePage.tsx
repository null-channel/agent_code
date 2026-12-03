// PLACEHOLDER usage page, to be replaced by work package A8: totals by agent from
// `usage/summary`, as a plain table of the six numbers.

import type { UsageSummaryResult } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { formatUsage, USAGE_LABELS, type UsageView } from "../../common/format";
import type { RouteProps } from "../../extensions/types";

const COLUMNS: readonly (keyof UsageView)[] = [
  "tokens",
  "cost",
  "time",
  "turns",
  "changes",
  "context",
];

export function UsagePage({ connection }: RouteProps) {
  const [result, setResult] = useState<UsageSummaryResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const call = connection?.call;

  useEffect(() => {
    if (call === undefined) return;
    let live = true;
    call("usage/summary", { group_by: "agent" }).then(
      (r) => {
        if (live) setResult(r);
      },
      (err: unknown) => {
        if (live) setError(err instanceof Error ? err.message : String(err));
      },
    );
    return () => {
      live = false;
    };
  }, [call]);

  return (
    <div className="mx-auto max-w-5xl p-4 md:p-6">
      <h1 className="mb-4 text-lg font-semibold">Usage by agent</h1>
      {connection === null ? <p className="text-sm text-muted">Not connected.</p> : null}
      {error !== null ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
      {result !== null ? (
        <div className="overflow-x-auto">
          <table className="w-full text-left text-sm">
            <thead className="text-xs text-muted">
              <tr>
                <th className="py-1 pr-4">Agent</th>
                {COLUMNS.map((c) => (
                  <th key={c} className="py-1 pr-4">
                    {USAGE_LABELS[c]}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {[...result.groups, { ...result.total, key: "", label: "Total" }].map((g) => {
                const v = formatUsage(g.usage, g.turns);
                return (
                  <tr key={g.key || "total"} className="border-t border-line">
                    <td className="py-1 pr-4 font-medium">{g.label ?? g.key}</td>
                    {COLUMNS.map((c) => (
                      <td key={c} className="py-1 pr-4">
                        {v[c]}
                      </td>
                    ))}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      ) : null}
    </div>
  );
}
