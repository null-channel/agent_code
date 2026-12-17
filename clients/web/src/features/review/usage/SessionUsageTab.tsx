// The session's Usage tab: the six numbers for the session, then one row per turn the view
// holds (undone turns included, because their tokens were spent), and the server's rows for
// the session (background calls included) on request. With the Vim keys the session's
// numbers and the turns are rows of one pane, and Enter on one shows the server's rows behind
// it in the turns pane.

import type { SessionView } from "@agentcode/client";
import type { Turn } from "@agentcode/protocol";
import { useRef, useState } from "react";
import {
  Button,
  cx,
  formatUsage,
  Link,
  SCROLL_FOCUS,
  ScrollArea,
  USAGE_LABELS,
  useServerView,
} from "../../../common";
import { PlanLimits, usePlanLimits } from "../../../common/components/PlanLimits";
import { paneAttrs, rowAttrs } from "../../../common/hooks/keys";
import type { SessionFeatureProps } from "../../../extensions/types";
import { turnName } from "../changes/turns";
import { TotalNotes, USAGE_ORDER, UsageCell, UsageList } from "../shared/ui";
import type { DrillDown } from "./period";
import { TurnsPanel } from "./TurnsPanel";
import { TOTALS_PANE, useUsageKeys } from "./usage-keys";

/** How many turns the session has had (older turns may not be held). */
export function turnCount(view: SessionView): number {
  const last = view.turns[view.turns.length - 1];
  if (!view.hasOlder || last === undefined) return view.turns.length;
  return last.turn.index + 1;
}

const SESSION_ROW = "usage-session";
const TURN_ROW = "usage-turn:";

/** A minute either side of a turn: its rows started within it. */
const SLACK_MS = 60_000;

function shifted(ts: string, ms: number): string {
  return new Date(Date.parse(ts) + ms).toISOString();
}

/** The server's rows for one turn of a session. */
function turnDrill(turn: Turn): DrillDown {
  return {
    filter: { session_id: turn.session_id },
    since: shifted(turn.started_at, -SLACK_MS),
    ...(turn.completed_at !== undefined ? { until: shifted(turn.completed_at, SLACK_MS) } : {}),
    turnId: turn.id,
  };
}

export function SessionUsageTab({ view, session, call }: SessionFeatureProps) {
  const server = useServerView();
  const plan = usePlanLimits(view);
  // Whose rows are shown: the session's (the button), or one turn's (Enter on its row).
  const [shown, setShown] = useState<"session" | Turn | null>(null);
  // Bumped by `R`: the rows are loaded again.
  const [loads, setLoads] = useState(0);
  // The button that shows the rows is gone while they are shown; closing them returns the
  // focus to it, or to the row they were opened from.
  const actions = useRef<HTMLDivElement>(null);
  const openedFrom = useRef<HTMLElement | null>(null);
  // Set by the button: the rows take the focus when a person asks for them, not on a remount.
  const focusRows = useRef(false);
  const usage = view.usage ?? {};
  const agentName = (id: string) => server.agents.find((a) => a.id === id)?.name ?? id;

  useUsageKeys({
    open: (id, row) => {
      const turn = id.startsWith(TURN_ROW)
        ? view.turns.find((t) => `${TURN_ROW}${t.turn.id}` === id)?.turn
        : undefined;
      if (id !== SESSION_ROW && turn === undefined) return false;
      openedFrom.current = row;
      focusRows.current = true;
      setShown(turn ?? "session");
      return true;
    },
    close: () => {
      if (shown === null) return false;
      setShown(null);
      return true;
    },
    reload: () => {
      if (shown === null) return false;
      setLoads((n) => n + 1);
      return true;
    },
  });

  const drill: DrillDown | null =
    shown === null
      ? null
      : shown === "session"
        ? { filter: { session_id: session.id } }
        : turnDrill(shown);

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4">
      {plan ? <PlanLimits {...plan} /> : null}
      <div className="flex flex-col gap-4" {...paneAttrs(TOTALS_PANE)}>
        <section
          aria-label="Session usage"
          className={cx("flex flex-col gap-2 rounded-md", SCROLL_FOCUS)}
          {...rowAttrs(SESSION_ROW)}
        >
          <h2 className="text-sm font-semibold">This session</h2>
          <UsageList usage={usage} turns={turnCount(view)} label="Session usage" />
          <TotalNotes mixed={usage.billing === "mixed"} />
        </section>

        <section aria-label="Usage by turn" className="flex flex-col gap-2">
          <h2 className="text-sm font-semibold">By turn</h2>
          {view.turns.length === 0 ? (
            <p className="text-sm text-muted">No turns yet.</p>
          ) : (
            <ScrollArea label="Turns" className="overflow-x-auto rounded-md border border-line">
              <table className="w-full text-left text-xs" aria-label="Turns">
                <thead className="bg-raised text-muted">
                  <tr>
                    <th scope="col" className="px-2 py-1.5 font-medium">
                      Turn
                    </th>
                    {USAGE_ORDER.map((c) => (
                      <th key={c} scope="col" className="px-2 py-1.5 font-medium whitespace-nowrap">
                        {USAGE_LABELS[c]}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {view.turns.map(({ turn }) => {
                    const v = formatUsage(turn.usage, null);
                    return (
                      <tr
                        key={turn.id}
                        data-turn={turn.id}
                        className={cx("border-t border-line align-top", SCROLL_FOCUS)}
                        {...rowAttrs(`${TURN_ROW}${turn.id}`)}
                      >
                        <th scope="row" className="px-2 py-1.5 font-medium whitespace-nowrap">
                          {turnName(turn)}
                          {turn.rewound_at !== undefined ? (
                            <span className="ml-1 font-normal text-muted">(undone)</span>
                          ) : null}
                          {turn.status === "running" ? (
                            <span className="ml-1 font-normal text-muted">(running)</span>
                          ) : null}
                        </th>
                        {USAGE_ORDER.map((c) => (
                          <td key={c} className="px-2 py-1.5" data-usage={c}>
                            <UsageCell usage={turn.usage} view={v} name={c} />
                          </td>
                        ))}
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </ScrollArea>
          )}
          {view.hasOlder ? (
            <p className="text-xs text-muted">Older turns are not loaded here.</p>
          ) : null}
        </section>
      </div>

      {/* Outside the pane of totals: the turns are a pane of their own beside it. */}
      <div className="-mt-2 flex flex-col gap-2">
        <div ref={actions} className="flex flex-wrap gap-2">
          {shown === null ? (
            <Button
              size="sm"
              onClick={() => {
                openedFrom.current = null;
                focusRows.current = true;
                setShown("session");
              }}
            >
              Show the server's rows for this session
            </Button>
          ) : null}
          <Link to="/usage" className="text-sm text-accent hover:underline">
            All usage
          </Link>
        </div>
        {drill !== null ? (
          <TurnsPanel
            generation={loads}
            call={call}
            title={
              shown === "session" || shown === null
                ? "Rows for this session"
                : `Rows for ${turnName(shown).toLowerCase()}`
            }
            drill={drill}
            sessionName={() => session.title ?? "Untitled session"}
            agentName={agentName}
            onClose={() => setShown(null)}
            returnFocus={() =>
              (openedFrom.current?.isConnected === true ? openedFrom.current : null) ??
              actions.current?.querySelector("button") ??
              null
            }
            focusRequest={focusRows}
          />
        ) : null}
      </div>
    </div>
  );
}
