import { type SessionView, subagentRuns } from "@agentcode/client";
import { useState } from "react";
import { Dialog, Icon, Link, pathOf, Revealed, StatusDot } from "../../common";
import type { Call } from "../../extensions/types";
import { SubagentActivity } from "./SubagentActivity";
import { subagentInfo } from "./subagent-info";

export function RunningSubagents({ view, call }: { view: SessionView; call: Call }) {
  const [selected, select] = useState<string>();
  const runs = subagentRuns(view);
  const running = runs.filter((r) => r.item.status === "in_progress");
  // Keep the result open if the selected task finishes while being read.
  const active = selected && runs.find((r) => r.item.id === selected);
  const all = pathOf("s", view.sessionId, "subagents");
  return (
    <>
      {running.length > 0 && (
        <section
          aria-label="Running subagents"
          className="shrink-0 border-b border-line bg-surface"
        >
          <div className="mx-auto flex max-w-3xl items-center gap-3 px-4 py-2 text-xs">
            <Link
              to={all}
              className="flex shrink-0 items-center gap-1.5 font-medium hover:text-accent"
            >
              <Icon name="subagent" size={15} />
              Subagents
              <span className="text-accent">{running.length} running</span>
            </Link>
            <div className="flex min-w-0 gap-1.5 overflow-x-auto">
              {running.map((run) => (
                <button
                  key={run.item.id}
                  type="button"
                  aria-haspopup="dialog"
                  onClick={() => select(run.item.id)}
                  className="flex max-w-52 shrink-0 items-center gap-1.5 rounded-md border border-line px-2 py-1 hover:border-accent hover:bg-raised"
                >
                  <StatusDot status={run.needsAnswer ? "waiting" : "running"} />
                  <Revealed className="truncate" text={subagentInfo(run.item).title} />
                  {run.needsAnswer && <span className="shrink-0 text-warn">Needs answer</span>}
                </button>
              ))}
            </div>
          </div>
        </section>
      )}
      {active && (
        <Dialog
          wide
          open
          title="Subagent activity"
          onClose={() => select(undefined)}
          footer={
            <>
              {active.needsAnswer && (
                <button
                  type="button"
                  className="mr-auto text-sm text-accent hover:underline"
                  onClick={() => select(undefined)}
                >
                  Answer in conversation
                </button>
              )}
              <Link
                to={all}
                onClick={() => select(undefined)}
                className="text-sm text-accent hover:underline"
              >
                View all subagents
              </Link>
            </>
          }
        >
          <SubagentActivity run={active} view={view} call={call} />
        </Dialog>
      )}
    </>
  );
}
