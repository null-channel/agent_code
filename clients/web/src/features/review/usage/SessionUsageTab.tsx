// The session's Usage tab: the six numbers for the session, then one row per turn the view
// holds (undone turns included, because their tokens were spent), and the server's rows for
// the session (background calls included) on request.

import type { SessionView } from "@agentcode/client";
import { useRef, useState } from "react";
import {
  Button,
  formatUsage,
  Link,
  ScrollArea,
  USAGE_LABELS,
  useServerView,
} from "../../../common";
import type { SessionFeatureProps } from "../../../extensions/types";
import { turnName } from "../changes/turns";
import { TotalNotes, USAGE_ORDER, UsageCell, UsageList } from "../shared/ui";
import { TurnsPanel } from "./TurnsPanel";

/** How many turns the session has had (older turns may not be held). */
export function turnCount(view: SessionView): number {
  const last = view.turns[view.turns.length - 1];
  if (!view.hasOlder || last === undefined) return view.turns.length;
  return last.turn.index + 1;
}

export function SessionUsageTab({ view, session, call }: SessionFeatureProps) {
  const server = useServerView();
  const [rows, setRows] = useState(false);
  // The button that shows the rows is gone while they are shown; closing them returns the
  // focus to it.
  const actions = useRef<HTMLDivElement>(null);
  // Set by the button: the rows take the focus when a person asks for them, not on a remount.
  const focusRows = useRef(false);
  const usage = view.usage ?? {};
  const agentName = (id: string) => server.agents.find((a) => a.id === id)?.name ?? id;

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4">
      <section aria-label="Session usage" className="flex flex-col gap-2">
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
                      className="border-t border-line align-top"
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
        <div ref={actions} className="flex flex-wrap gap-2">
          {!rows ? (
            <Button
              size="sm"
              onClick={() => {
                focusRows.current = true;
                setRows(true);
              }}
            >
              Show the server's rows for this session
            </Button>
          ) : null}
          <Link to="/usage" className="text-sm text-accent hover:underline">
            All usage
          </Link>
        </div>
        {rows ? (
          <TurnsPanel
            call={call}
            title="Rows for this session"
            drill={{ filter: { session_id: session.id } }}
            sessionName={() => session.title ?? "Untitled session"}
            agentName={agentName}
            onClose={() => setRows(false)}
            returnFocus={() => actions.current?.querySelector("button") ?? null}
            focusRequest={focusRows}
          />
        ) : null}
      </section>
    </div>
  );
}
