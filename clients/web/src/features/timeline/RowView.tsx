// One row of the timeline: a turn's header, an item, a request record, a turn's closing
// line, or the top of the history. Memoised on the row, which keeps its identity while its
// content is unchanged (see rows.ts).

import type { Turn } from "@agentcode/protocol";
import { memo } from "react";
import { Button, cx, DASH, formatCost, formatDuration, Icon } from "../../common";
import { rowAttrs } from "../../common/hooks/keys";
import { own } from "../../common/lookup";
import { Progress, PromptPreview } from "../../common/prompt/PromptPreview";
import type { Outgoing } from "../../common/prompt/session-prompt";
import { isCursorRow } from "./cursor-rows";
import { ItemView } from "./ItemView";
import { Chevron } from "./parts";
import { RequestRecord } from "./RequestRecord";
import { isUndone, type Row } from "./rows";
import { renderProbe, useTimelineState } from "./state";

/** The state of paging older history. */
export type OlderState = "idle" | "loading" | "failed";

/** The rows the timeline shows: the built rows plus the top of the history. */
export type ListRow =
  | Row
  | { readonly type: "outgoing"; readonly key: "outgoing"; readonly prompt: Outgoing }
  | { readonly type: "working"; readonly key: "working" }
  | { readonly type: "older"; readonly key: "older"; readonly state: OlderState };

export const RowView = memo(function RowView({ row }: { readonly row: ListRow }) {
  renderProbe.listener?.(`row:${row.key}`);
  // The rows the keys' cursor stops on (docs/keyboard.md 3.3); the engine makes them
  // focusable while the Vim keys are on, and the focus ring is the cursor.
  const cursor = isCursorRow(row);
  return (
    <div
      className="mx-auto w-full max-w-3xl rounded-sm px-4 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
      data-row={row.type}
      {...(cursor ? rowAttrs(row.key) : {})}
    >
      <RowBody row={row} />
    </div>
  );
});

function RowBody({ row }: { readonly row: ListRow }) {
  switch (row.type) {
    case "outgoing":
      return (
        <PromptPreview draft={row.prompt.draft} label={row.prompt.accepted ? "Sent" : "Sending…"} />
      );
    case "working":
      return (
        <div className="py-2">
          <Progress>Working…</Progress>
        </div>
      );
    case "older":
      return <Older state={row.state} />;
    case "empty":
      return (
        <p className="py-6 text-sm text-muted" data-empty="">
          No turns yet. Send a prompt to start.
        </p>
      );
    case "orphans":
      return (
        <p className="pt-4 pb-1 text-xs text-muted" data-orphans={row.turnId}>
          Part of an earlier turn
        </p>
      );
    case "turn":
      return <TurnHeader turn={row.turn} open={row.open} count={row.count} />;
    case "item":
      return (
        <div className={cx("py-1.5", row.undone && "opacity-60")}>
          <ItemView node={row.node} />
        </div>
      );
    case "request":
      return (
        <div className="py-1">
          <RequestRecord request={row.request} />
        </div>
      );
    case "turn-end":
      return <TurnEnd turn={row.turn} />;
    default:
      return null;
  }
}

function Older({ state }: { readonly state: OlderState }) {
  const { loadOlder } = useTimelineState();
  return (
    <div className="flex justify-center py-3" data-older={state}>
      {state === "failed" ? (
        <Button size="sm" variant="ghost" icon="refresh" onClick={loadOlder}>
          Could not load earlier items. Try again
        </Button>
      ) : (
        <Button size="sm" variant="ghost" disabled={state === "loading"} onClick={loadOlder}>
          {state === "loading" ? "Loading earlier items…" : "Load earlier items"}
        </Button>
      )}
    </div>
  );
}

const TURN_STATUS: Readonly<Record<string, string>> = {
  running: "Running",
  completed: "Done",
  failed: "Failed",
  interrupted: "Interrupted",
};

const TURN_STATUS_CLASS: Readonly<Record<string, string>> = {
  running: "text-accent",
  completed: "text-muted",
  failed: "text-danger",
  interrupted: "text-warn",
};

function TurnHeader({
  turn,
  open,
  count,
}: {
  readonly turn: Turn;
  readonly open: boolean;
  readonly count: number;
}) {
  const { setUndoneOpen } = useTimelineState();
  const undone = isUndone(turn);
  const duration = turn.usage?.duration_ms?.total;
  const cost = turn.usage?.cost;
  const costText =
    cost !== undefined && cost !== null ? formatCost(cost, turn.usage.billing).text : undefined;
  return (
    <header
      className="mt-4 flex flex-wrap items-center gap-x-2 gap-y-0.5 border-t border-line pt-2 text-xs text-muted"
      data-turn={turn.id}
      data-turn-status={turn.status}
      data-turn-undone={undone ? "" : undefined}
    >
      <span className="font-medium">Turn {turn.index + 1}</span>
      <span
        className={own(TURN_STATUS_CLASS, turn.status) ?? "text-muted"}
        data-status={turn.status}
      >
        {own(TURN_STATUS, turn.status) ?? turn.status}
      </span>
      {typeof duration === "number" && turn.status !== "running" ? (
        <span data-turn-duration="">{formatDuration(duration)}</span>
      ) : null}
      {costText !== undefined && costText !== DASH ? (
        <span data-turn-cost="">{costText}</span>
      ) : null}
      {undone ? (
        <>
          <span className="rounded bg-raised px-1.5 text-warn" data-undone="">
            Undone
          </span>
          <button
            type="button"
            className="inline-flex items-center gap-1 hover:text-fg"
            aria-expanded={open}
            onClick={() => setUndoneOpen(turn.id, !open)}
          >
            <Chevron open={open} />
            {open ? "Hide" : `Show ${count} ${count === 1 ? "item" : "items"}`}
          </button>
        </>
      ) : null}
    </header>
  );
}

function TurnEnd({ turn }: { readonly turn: Turn }) {
  let text: string;
  if (turn.status === "failed") text = "This turn failed.";
  else if (turn.status === "interrupted") text = "This turn was interrupted.";
  else if (turn.stop_reason === "max_turns") text = "The agent stopped at its turn limit.";
  else if (turn.stop_reason === "refusal") text = "The agent declined to continue.";
  else text = `This turn ended: ${turn.status}.`;
  const bad = turn.status === "failed";
  return (
    <div
      className={cx("flex items-start gap-1.5 py-1 text-xs", bad ? "text-danger" : "text-warn")}
      role={bad ? "status" : undefined}
      data-turn-end={turn.status}
    >
      <Icon name="alert" size={14} className="mt-px shrink-0" />
      <p className="min-w-0 break-words whitespace-pre-wrap">
        {text}
        {turn.error !== undefined && turn.error !== null && turn.error !== "" ? (
          <>
            {" "}
            <span data-turn-error="">{turn.error}</span>
          </>
        ) : null}
      </p>
    </div>
  );
}
