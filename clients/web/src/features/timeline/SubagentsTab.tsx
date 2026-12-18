// A session's delegation history. Keep selection by invocation ID as reports
// arrive. The same item renderer as the conversation shows the full subtree.
import { type SubagentRun, subagentRuns } from "@agentcode/client";
import { isKnownItem } from "@agentcode/protocol";
import { useState } from "react";
import {
  Button,
  cx,
  formatDuration,
  Icon,
  Link,
  pathOf,
  RelativeTime,
  Revealed,
  useAction,
} from "../../common";
import type { SessionFeatureProps } from "../../extensions/types";
import { ItemStatusText } from "./parts";
import { SubagentActivity } from "./SubagentActivity";
import { subagentInfo } from "./subagent-info";

export function SubagentsTab(props: SessionFeatureProps) {
  return <Tracker key={props.session.id} {...props} />;
}

function Tracker({ view, client, call, session }: SessionFeatureProps) {
  const runs = subagentRuns(view);
  const [selected, select] = useState<string>();
  const older = useAction();
  const active =
    runs.find((r) => r.item.id === selected) ??
    runs.findLast((r) => r.item.status === "in_progress") ??
    runs.at(-1);
  const running = runs.filter((r) => r.item.status === "in_progress").length;
  return (
    <div className="@container mx-auto max-w-6xl p-4">
      <header className="mb-3 flex flex-wrap items-center gap-3">
        <Icon name="subagent" />
        <h2 className="font-semibold">Subagents</h2>
        <span role="status" className="text-xs text-muted">
          {runs.length} {view.hasOlder ? "loaded" : "total"} · {running} running
        </span>
        {view.hasOlder && (
          <Button
            variant="ghost"
            size="sm"
            disabled={older.busy}
            onClick={() => void older.run(() => client.loadOlder(session.id))}
          >
            {older.busy ? "Loading…" : "Load earlier history"}
          </Button>
        )}
      </header>
      {older.error && (
        <p role="alert" className="mb-3 text-sm text-danger">
          {older.error}
        </p>
      )}
      {!active ? (
        <p className="text-sm text-muted">
          {view.hasOlder
            ? "No subagents in the loaded history."
            : "No tasks have been delegated in this session."}
        </p>
      ) : (
        <div className="grid min-w-0 gap-4 @min-[44rem]:grid-cols-[minmax(16rem,1fr)_2fr]">
          <ol
            aria-label="Delegated tasks"
            className="flex max-h-56 min-w-0 flex-col gap-1 overflow-auto @min-[44rem]:max-h-[65dvh]"
          >
            {runs.toReversed().map((run) => (
              <li key={run.item.id}>
                <Task
                  run={run}
                  selected={run.item.id === active.item.id}
                  onSelect={() => select(run.item.id)}
                />
              </li>
            ))}
          </ol>
          <section className="min-w-0" aria-label="Subagent activity">
            {active.needsAnswer && (
              <Link
                className="mb-2 inline-block text-sm text-accent underline"
                to={pathOf("s", session.id)}
              >
                Answer in conversation
              </Link>
            )}
            <SubagentActivity run={active} view={view} call={call} />
          </section>
        </div>
      )}
    </div>
  );
}

function Task({
  run,
  selected,
  onSelect,
}: {
  run: SubagentRun;
  selected: boolean;
  onSelect: () => void;
}) {
  const { item, steps, turn, parent } = run;
  const { title, task, model, effort } = subagentInfo(item);
  const elapsed = item.completed_at
    ? Date.parse(item.completed_at) - Date.parse(item.created_at)
    : undefined;
  const last = steps.at(-1);
  const activity =
    last && isKnownItem(last) && last.kind === "tool_call"
      ? (last.tool.title ?? last.tool.name)
      : null;
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-pressed={selected}
      className={cx(
        "flex w-full flex-col gap-1 rounded-md border p-3 text-left text-xs text-muted hover:bg-raised",
        selected ? "border-accent bg-surface" : "border-line",
      )}
    >
      <span className="flex w-full items-center justify-between gap-1">
        <span>
          {turn ? `Turn ${turn.index + 1}` : "Earlier turn"} · <RelativeTime ts={item.created_at} />
        </span>
        <ItemStatusText status={item.status} />
      </span>
      <span className="line-clamp-2 break-words text-sm font-medium text-fg">
        <Revealed text={title} />
      </span>
      {model && (
        <span className="w-full truncate">
          <Revealed text={model} />
          {effort && (
            <>
              {" "}
              · <Revealed text={effort} />
            </>
          )}
        </span>
      )}
      {task && task !== title && (
        <Revealed className="line-clamp-2 [overflow-wrap:anywhere]" text={task.slice(0, 300)} />
      )}
      {parent && (
        <span className="w-full truncate">
          From <Revealed text={subagentInfo(parent).title} />
        </span>
      )}
      <span className="flex flex-wrap gap-x-2">
        <span>
          {steps.length} {steps.length === 1 ? "step" : "steps"}
        </span>
        {elapsed !== undefined && Number.isFinite(elapsed) && (
          <span>{formatDuration(elapsed)}</span>
        )}
        {run.needsAnswer && <span className="text-warn">Needs answer</span>}
      </span>
      {activity && item.status === "in_progress" && (
        <span className="w-full truncate">
          <Revealed text={activity} />
        </span>
      )}
    </button>
  );
}
