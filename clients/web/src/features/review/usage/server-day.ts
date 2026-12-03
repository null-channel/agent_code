// Which turns the server counted for one day. The server groups `usage/summary` by calendar
// day in its own time zone, and the protocol does not say which zone that is, so the browser
// cannot work out a day's bounds from the date alone (in another zone it would open the
// wrong turns). Instead the bounds are found from the server itself: every time zone in use
// is a whole number of quarter hours from UTC, so a day starts within a known 26-hour window
// on a quarter-hour; a binary search over that window with `usage/summary` (grouped by day)
// finds the instant before which every row belongs to an earlier day and from which every
// row belongs to this day or a later one. Twice (start and end), about seven calls each.
//
// CONTRACT: with the server's zone in `initialize` (or bounds per group in `usage/summary`)
// this would be one calculation with no calls.

import type { Timestamp, UsageFilter } from "@agentcode/protocol";
import type { Call } from "../../../extensions/types";

const QUARTER = 15 * 60_000;
const HOUR = 3_600_000;
const DAY = 24 * HOUR;
/** The earliest a day starts: in UTC+14. */
const EARLIEST = 14 * HOUR;
/** The latest a day starts: in UTC-12. */
const LATEST = 12 * HOUR;

/** The instants bounding the rows the server counted for a day. */
export interface DayBounds {
  readonly since: Timestamp;
  readonly until: Timestamp;
}

function utcMidnight(key: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(key);
  if (m === null) return null;
  const t = Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return Number.isNaN(t) ? null : t;
}

/**
 * The latest quarter hour `t` in `[lo, hi]` such that no row in `[lo, t)` is in a day for
 * which `reached(day)` holds. `reached` must hold for every day after the first one it holds
 * for (days only grow with time).
 */
async function lastQuarterBefore(
  call: Call,
  filter: UsageFilter | undefined,
  lo: number,
  hi: number,
  reached: (day: string) => boolean,
): Promise<number> {
  const clear = async (t: number): Promise<boolean> => {
    if (t <= lo) return true;
    const r = await call("usage/summary", {
      group_by: "day",
      since: new Date(lo).toISOString(),
      until: new Date(t).toISOString(),
      ...(filter !== undefined ? { filter } : {}),
    });
    return !r.groups.some((g) => reached(g.key));
  };
  let good = 0;
  let bad = Math.round((hi - lo) / QUARTER);
  if (await clear(lo + bad * QUARTER)) return lo + bad * QUARTER;
  // Invariant: `clear` holds at `good`, not at `bad`.
  while (bad - good > 1) {
    const mid = (good + bad) >> 1;
    if (await clear(lo + mid * QUARTER)) good = mid;
    else bad = mid;
  }
  return lo + good * QUARTER;
}

/**
 * The bounds of the rows the server counted for `day` (`YYYY-MM-DD`, as `usage/summary`
 * gives it), or null when `day` is not a date.
 */
export async function serverDayBounds(
  call: Call,
  day: string,
  filter?: UsageFilter,
): Promise<DayBounds | null> {
  const midnight = utcMidnight(day);
  if (midnight === null) return null;
  const start = await lastQuarterBefore(
    call,
    filter,
    midnight - EARLIEST,
    midnight + LATEST,
    (d) => d >= day,
  );
  const next = midnight + DAY;
  const end = await lastQuarterBefore(call, filter, next - EARLIEST, next + LATEST, (d) => d > day);
  return { since: new Date(start).toISOString(), until: new Date(end).toISOString() };
}
