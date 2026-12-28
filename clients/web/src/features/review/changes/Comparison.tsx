import type { WorkspaceDiffParams, WorkspaceDiffResult } from "@agentcode/protocol";
import { useState } from "react";
import type { Call } from "../../../extensions/types";
import { useLoad } from "../shared/load";

// CONTRACT: additive workspace/diff fields. Older servers ignore the preference
// and return their ordinary checkpoint diff without a branch_switch.
export type Comparison = "branch" | "workspace";
export type ReviewDiff = WorkspaceDiffResult & {
  branch_switch?: {
    from: string;
    to: string;
    base_ref: string | null;
    merge_base: string | null;
    comparison: Comparison;
  };
};

export function reviewDiff(
  call: Call,
  params: WorkspaceDiffParams,
  comparison: Comparison,
): Promise<ReviewDiff> {
  const request = { ...params, comparison };
  return call("workspace/diff", request);
}

export function useReviewDiff(key: string | null, call: Call, params: WorkspaceDiffParams) {
  const [comparison, setComparison] = useState<Comparison>("branch");
  const [diff, reload] = useLoad(key === null ? null : JSON.stringify([key, comparison]), () =>
    reviewDiff(call, params, comparison),
  );
  const change = diff.state === "ok" ? diff.value.branch_switch : undefined;
  const branch = change?.comparison === "branch";
  const chooser = change && (
    <div className="flex flex-col items-start gap-1 text-xs text-muted">
      <p className="break-all">
        Switched from <code>{change.from}</code> to <code>{change.to}</code>.
      </p>
      {change.merge_base && change.base_ref ? (
        <>
          <label className="flex flex-wrap items-center gap-2">
            Compare
            <select
              className="rounded border border-line bg-surface p-1 text-sm text-fg"
              value={change.comparison}
              onChange={(event) =>
                setComparison(event.target.value === "branch" ? "branch" : "workspace")
              }
            >
              <option value="branch">Branch changes</option>
              <option value="workspace">All workspace changes</option>
            </select>
          </label>
          {branch ? (
            <p className="break-all">
              Includes all work since the merge base with <code>{change.base_ref}</code> at{" "}
              <code title={change.merge_base}>{change.merge_base.slice(0, 8)}</code>.
            </p>
          ) : (
            <p>Includes files changed by the checkout.</p>
          )}
        </>
      ) : (
        <p>No merge base available. Showing all workspace changes, including the checkout.</p>
      )}
    </div>
  );
  return { diff, reload, chooser, branch, comparison };
}
