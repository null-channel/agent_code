// Number, usage and time formatting. The six usage numbers come from @agentcode/client, so
// the web UI shows exactly what every other client shows (docs/metrics.md section 1).

export {
  COST_LABELS,
  DASH,
  formatChanges,
  formatCompact,
  formatContext,
  formatCost,
  formatCount,
  formatDuration,
  formatMoney,
  formatPercent,
  formatTime,
  formatTokens,
  formatTurns,
  formatUsage,
  USAGE_LABELS,
  USAGE_NOTES,
  type UsageView,
  usageRows,
} from "@agentcode/client";

import { DASH } from "@agentcode/client";

/** Milliseconds since the epoch of an RFC 3339 timestamp, or NaN. */
function epoch(ts: string | null | undefined): number {
  return typeof ts === "string" ? Date.parse(ts) : Number.NaN;
}

/**
 * A short relative time: `just now`, `5m ago`, `3h ago`, `2d ago`, then the date. Future
 * times (clock skew) read as `just now`.
 */
export function formatRelativeTime(
  ts: string | null | undefined,
  now: number = Date.now(),
): string {
  const t = epoch(ts);
  if (Number.isNaN(t)) return DASH;
  const secs = Math.floor((now - t) / 1000);
  if (secs < 45) return "just now";
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${Math.max(mins, 1)}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days}d ago`;
  return formatDate(ts);
}

/** A date in the reader's locale: `3 Dec 2026`. */
export function formatDate(ts: string | null | undefined): string {
  const t = epoch(ts);
  if (Number.isNaN(t)) return DASH;
  return new Intl.DateTimeFormat(undefined, { dateStyle: "medium" }).format(t);
}

/** A date and time in the reader's locale. */
export function formatDateTime(ts: string | null | undefined): string {
  const t = epoch(ts);
  if (Number.isNaN(t)) return DASH;
  return new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" }).format(t);
}

/** A clock time in the reader's locale: `14:05`. */
export function formatClock(ts: string | null | undefined): string {
  const t = epoch(ts);
  if (Number.isNaN(t)) return DASH;
  return new Intl.DateTimeFormat(undefined, { timeStyle: "short" }).format(t);
}
