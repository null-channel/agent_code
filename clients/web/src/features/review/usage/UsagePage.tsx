// The usage page: totals by day, agent, model or project over a chosen period from
// `usage/summary`, each row opening the turns behind it from `usage/turns`, and an export
// of the rows built in the browser (docs/metrics.md section 1).

import type { UsageGroup, UsageGroupBy } from "@agentcode/protocol";
import { useMemo, useRef, useState } from "react";
import { Button, cx, formatDate, SelectField, TextField, useWording } from "../../../common";
import type { RouteProps } from "../../../extensions/types";
import { connectionKey, useLoad } from "../shared/load";
import { LoadState, Muted, TotalNotes } from "../shared/ui";
import { download, groupsToCsv, toJson } from "./export";
import {
  boundsOf,
  drillDownOf,
  GROUPINGS,
  localMidnight,
  PERIOD_PRESETS,
  type PeriodPreset,
} from "./period";
import { TurnsPanel } from "./TurnsPanel";
import { UsageTable } from "./UsageTable";

export function UsagePage({ connection, serverView }: RouteProps) {
  const { thisClient } = useWording();
  const [groupBy, setGroupBy] = useState<UsageGroupBy>("day");
  const [preset, setPreset] = useState<PeriodPreset>("7d");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [now, setNow] = useState(() => Date.now());
  const [chosen, setOpen] = useState<UsageGroup | null>(null);
  // Set when a person opens a row's turns: the panel takes the focus then, and only then.
  const focusTurns = useRef(false);
  const call = connection?.call;

  const bounds = useMemo(() => boundsOf(preset, from, to, now), [preset, from, to, now]);
  const conn = connectionKey(connection);
  const key = conn === null ? null : JSON.stringify({ groupBy, bounds, conn });
  const [summary, reload] = useLoad(key, () => {
    if (call === undefined) return Promise.reject(new Error("Not connected."));
    return call("usage/summary", { group_by: groupBy, ...bounds });
  });

  const agentName = (id: string) => serverView.agents.find((a) => a.id === id)?.name ?? id;
  const sessionName = (id: string) =>
    serverView.sessions.find((s) => s.id === id)?.title ?? "Untitled session";
  const projectName = (id: string) => serverView.projects.find((p) => p.id === id)?.name ?? id;
  const heading = GROUPINGS.find(([g]) => g === groupBy)?.[1] ?? groupBy;

  const nameOf = (g: UsageGroup): string => {
    if (groupBy === "day") {
      const d = localMidnight(g.key);
      return d !== null ? formatDate(d.toISOString()) : g.key;
    }
    if (g.label !== undefined && g.label !== "") return g.label;
    if (g.key === "") return "Not reported";
    if (groupBy === "agent") return agentName(g.key);
    if (groupBy === "project") return projectName(g.key);
    if (groupBy === "session") return sessionName(g.key);
    return g.key;
  };

  // The open group, while the summary shown still has it (another server's may not).
  const open =
    chosen !== null &&
    summary.state === "ok" &&
    summary.value.groups.some((g) => g.key === chosen.key)
      ? chosen
      : null;
  const drill = open !== null ? drillDownOf(groupBy, open.key, bounds) : null;
  const canDrill = drillDownOf(groupBy, "2000-01-01", bounds) !== null;
  const stamp = new Date(now).toISOString().slice(0, 10);

  if (connection === null) {
    return (
      <div className="mx-auto max-w-6xl p-4 md:p-6">
        <h1 className="mb-4 text-lg font-semibold">Usage</h1>
        <Muted>Not connected.</Muted>
      </div>
    );
  }

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-4 p-4 md:p-6">
      <div>
        <h1 className="text-lg font-semibold">Usage</h1>
        <p className="text-sm text-muted">
          What your agents consumed and produced, from this server's database. It never leaves the
          server.
        </p>
      </div>

      <div className="flex flex-wrap items-end gap-3">
        <fieldset className="flex flex-col gap-1">
          <legend className="mb-1 text-sm font-medium">Group by</legend>
          <div className="flex gap-1">
            {GROUPINGS.map(([g, label]) => (
              <button
                key={g}
                type="button"
                aria-pressed={groupBy === g}
                onClick={() => {
                  setGroupBy(g);
                  setOpen(null);
                }}
                className={cx(
                  "rounded-md border border-line px-2.5 py-1 text-sm",
                  groupBy === g ? "bg-raised font-medium" : "hover:bg-raised",
                )}
              >
                {label}
              </button>
            ))}
          </div>
        </fieldset>
        <div className="w-44">
          <SelectField
            label="Period"
            value={preset}
            onChange={(e) => {
              setPreset(e.target.value as PeriodPreset);
              setNow(Date.now());
              setOpen(null);
            }}
          >
            {PERIOD_PRESETS.map(([p, label]) => (
              <option key={p} value={p}>
                {label}
              </option>
            ))}
          </SelectField>
        </div>
        {preset === "custom" ? (
          <>
            <div className="w-40">
              <TextField
                label="From"
                type="date"
                value={from}
                onChange={(e) => setFrom(e.target.value)}
              />
            </div>
            <div className="w-40">
              <TextField
                label="To"
                type="date"
                value={to}
                onChange={(e) => setTo(e.target.value)}
              />
            </div>
          </>
        ) : null}
        <Button
          icon="refresh"
          onClick={() => {
            setNow(Date.now());
            reload();
          }}
        >
          Refresh
        </Button>
      </div>

      <LoadState loaded={summary} what="usage" />
      {summary.state === "ok" ? (
        <>
          <UsageTable
            heading={heading}
            groups={summary.value.groups}
            total={summary.value.total}
            nameOf={nameOf}
            open={open?.key ?? null}
            onOpen={
              canDrill
                ? (g) => {
                    const next = open?.key === g.key ? null : g;
                    focusTurns.current = next !== null;
                    setOpen(next);
                  }
                : null
            }
          />
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              onClick={() =>
                download(
                  `usage-by-${groupBy}-${stamp}.csv`,
                  groupsToCsv(groupBy, summary.value.groups, summary.value.total),
                  "text/csv",
                )
              }
            >
              Export as CSV
            </Button>
            <Button
              size="sm"
              onClick={() =>
                download(
                  `usage-by-${groupBy}-${stamp}.json`,
                  toJson({ group_by: groupBy, ...bounds, ...summary.value }),
                  "application/json",
                )
              }
            >
              Export as JSON
            </Button>
          </div>
          <TotalNotes mixed={summary.value.total.usage.billing === "mixed"} />
          {groupBy === "day" ? (
            <p className="text-xs text-muted" data-testid="server-days">
              Days are calendar days in the server's time zone, which may differ from that of{" "}
              {thisClient}; a day's turns are the ones the server counted for it.
            </p>
          ) : null}
          {open !== null && drill !== null ? (
            <TurnsPanel
              key={conn ?? ""}
              call={connection.call}
              title={`Turns behind ${nameOf(open)}`}
              drill={drill}
              sessionName={sessionName}
              agentName={agentName}
              onClose={() => setOpen(null)}
              focusRequest={focusTurns}
            />
          ) : null}
        </>
      ) : null}
    </div>
  );
}
