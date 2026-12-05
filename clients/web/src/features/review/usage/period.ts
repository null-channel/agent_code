// The period a usage page covers, and the filter that opens the turns behind one row.

import type {
  ProjectId,
  SessionId,
  Timestamp,
  TurnId,
  UsageFilter,
  UsageGroupBy,
} from "@agentcode/protocol";

/** A preset period, or custom dates. */
export type PeriodPreset = "1d" | "7d" | "30d" | "90d" | "all" | "custom";

export const PERIOD_PRESETS: readonly (readonly [PeriodPreset, string])[] = [
  ["1d", "Last 24 hours"],
  ["7d", "Last 7 days"],
  ["30d", "Last 30 days"],
  ["90d", "Last 90 days"],
  ["all", "All time"],
  ["custom", "Custom dates"],
];

/** The groupings the page offers, with their column heading. */
export const GROUPINGS: readonly (readonly [UsageGroupBy, string])[] = [
  ["day", "Day"],
  ["agent", "Agent"],
  ["model", "Model"],
  ["project", "Project"],
];

/** A period as `usage/*` takes it: each bound absent for none. */
export interface Bounds {
  readonly since?: Timestamp;
  readonly until?: Timestamp;
}

const DAY_MS = 86_400_000;

/** Local midnight at the start of a `YYYY-MM-DD` date, or null when it is not one. */
export function localMidnight(date: string): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (m === null) return null;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return Number.isNaN(d.getTime()) ? null : d;
}

/** The day after a local date, at local midnight. */
function nextDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1);
}

/**
 * The bounds of a period. `from` and `to` are `YYYY-MM-DD` (both included) for `custom`;
 * a missing or invalid date leaves that side open. Bounds are whole minutes so the key of
 * a load does not change on every render.
 */
export function boundsOf(preset: PeriodPreset, from: string, to: string, now: number): Bounds {
  if (preset === "all") return {};
  if (preset === "custom") {
    const start = localMidnight(from);
    const end = localMidnight(to);
    return {
      ...(start !== null ? { since: start.toISOString() } : {}),
      ...(end !== null ? { until: nextDay(end).toISOString() } : {}),
    };
  }
  const days = preset === "1d" ? 1 : preset === "7d" ? 7 : preset === "30d" ? 30 : 90;
  const minute = Math.floor(now / 60_000) * 60_000;
  return { since: new Date(minute - days * DAY_MS).toISOString() };
}

function later(a: Timestamp | undefined, b: Timestamp | undefined): Timestamp | undefined {
  if (a === undefined) return b;
  if (b === undefined) return a;
  return Date.parse(a) >= Date.parse(b) ? a : b;
}

function earlier(a: Timestamp | undefined, b: Timestamp | undefined): Timestamp | undefined {
  if (a === undefined) return b;
  if (b === undefined) return a;
  return Date.parse(a) <= Date.parse(b) ? a : b;
}

/** What `usage/turns` needs to list the rows behind one group of a summary. */
export interface DrillDown extends Bounds {
  readonly filter?: UsageFilter;
  /**
   * Only rows without a model. The server groups those under the empty key, but its
   * `model` filter cannot select them, so the rows are filtered here.
   */
  readonly withoutModel?: true;
  /**
   * Only this turn's rows (the session's Usage tab, Enter on a turn). `usage/turns` has no
   * turn filter, so the rows are filtered here.
   */
  readonly turnId?: TurnId;
  /**
   * Only the rows the server counted for this day (`YYYY-MM-DD`). The server groups days in
   * its own time zone, which the protocol does not give, so the bounds are found from the
   * server first (see `serverDayBounds`) and then narrowed to the period.
   */
  readonly serverDay?: string;
}

/** The narrower of two periods. */
export function intersect(a: Bounds, b: Bounds): Bounds {
  const since = later(a.since, b.since);
  const until = earlier(a.until, b.until);
  return {
    ...(since !== undefined ? { since } : {}),
    ...(until !== undefined ? { until } : {}),
  };
}

/**
 * The rows behind the group `key` of a summary grouped by `groupBy` over `bounds`. A day is
 * the server's day (`serverDay`), whatever the browser's time zone. Null when the grouping
 * is not one this version knows how to filter.
 */
export function drillDownOf(groupBy: UsageGroupBy, key: string, bounds: Bounds): DrillDown | null {
  switch (groupBy) {
    case "agent":
      return { ...bounds, filter: { agent_id: key } };
    case "model":
      return key === "" ? { ...bounds, withoutModel: true } : { ...bounds, filter: { model: key } };
    case "project":
      return { ...bounds, filter: { project_id: key as ProjectId } };
    case "session":
      return { ...bounds, filter: { session_id: key as SessionId } };
    case "day":
      return /^\d{4}-\d{2}-\d{2}$/.test(key) ? { ...bounds, serverDay: key } : null;
    default:
      return null;
  }
}
