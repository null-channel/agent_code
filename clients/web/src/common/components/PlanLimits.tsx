// Account limits reported in this session are independent of its token totals.
import type { SessionView } from "@agentcode/client";
import { formatDateTime, formatDuration, formatRelativeTime } from "../format";
import { useServerView } from "../hooks/app";
import { useNow } from "../hooks/now";
import { cx } from "./cx";

type Report = SessionView["rateLimits"][number];

function windowName(limit: string | undefined): string {
  const name = limit?.trim();
  if (!name) return "Current limit";
  return name
    .replace(/^five_hour(?=_|$)/, "5h")
    .replace(/^seven_day(?=_|$)/, "Weekly")
    .replace(/\b1w$/, "Weekly")
    .replaceAll("_", " ");
}

function remaining(used: number): string {
  const left = Math.round((1 - used) * 100);
  if (left === 0 && used < 1) return "<1% left";
  return `${left}% left`;
}

function describe(report: Report) {
  const fraction = report.used_fraction;
  const used =
    fraction !== undefined && Number.isFinite(fraction) ? Math.min(1, Math.max(0, fraction)) : null;
  const blocked = report.status === "rejected" || used === 1;
  const warning = report.status === "warning" || (used !== null && used >= 0.8);
  // A provider can reject requests for the whole plan even when an
  // individual window still has capacity.
  let status = report.status === "allowed" ? "Available" : "Unknown";
  if (blocked) status = used !== null && used < 1 ? "Blocked" : "Limit reached";
  else if (warning) status = "Near limit";
  return {
    report,
    name: windowName(report.limit),
    used,
    status,
    label: used === null ? status : remaining(used),
    severity: blocked ? 2 : warning ? 1 : 0,
    color: blocked ? "text-danger" : warning ? "text-warn" : "text-accent",
  };
}

type Limit = ReturnType<typeof describe>;

export function usePlanLimits(view: SessionView) {
  const server = useServerView();
  const now = useNow();
  const live = view.runningTurn?.usage.billing;
  const billing = live && live !== "unknown" ? live : view.usage?.billing;
  const current =
    billing === "mixed"
      ? view.turns.findLast(({ turn }) => turn.usage.billing && turn.usage.billing !== "unknown")
          ?.turn.usage.billing
      : billing;
  const account =
    current === undefined || current === "unknown"
      ? server.agents.find((a) => a.id === view.session?.agent_id)?.probe?.billing
      : current;
  if (!view.capabilities?.rate_limits || account !== "subscription") return null;

  // Never infer a fresh allowance after a reset. Wait for another report.
  const limits = view.rateLimits
    .filter((r) => !(r.resets_at && Date.parse(r.resets_at) <= now))
    .map(describe)
    .sort(
      (a, b) =>
        b.severity - a.severity || (b.used ?? -1) - (a.used ?? -1) || a.name.localeCompare(b.name),
    );
  return { limits, now };
}

function countdown(ms: number): string {
  if (ms < 60_000) return "<1m";
  if (ms < 86_400_000) return formatDuration(Math.floor(ms / 60_000) * 60_000);
  const days = Math.floor(ms / 86_400_000);
  const hours = Math.floor(ms / 3_600_000) % 24;
  return hours ? `${days}d ${hours}h` : `${days}d`;
}

function WindowMeter({ limit, now, compact }: { limit: Limit; now: number; compact: boolean }) {
  const { report, name, used, status, label, severity, color } = limit;
  const reset = report.resets_at;
  const updated = report.reportedAt;
  return (
    <div className="min-w-0 space-y-1.5 text-xs tabular-nums">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 font-medium">
        <span className="wrap-anywhere">{name}</span>
        <span className={color}>
          {used !== null && severity > 0 ? `${status} · ` : ""}
          {label}
        </span>
      </div>
      {used !== null ? (
        <div className="h-1.5 overflow-hidden rounded-full bg-line" aria-hidden="true">
          <div
            className={cx("h-full rounded-full bg-current", color)}
            style={{ width: `${(1 - used) * 100}%` }}
          />
        </div>
      ) : null}
      <div className="flex flex-wrap justify-between gap-x-2 gap-y-1 text-muted">
        {reset && Number.isFinite(Date.parse(reset)) ? (
          <time dateTime={reset} title={formatDateTime(reset)}>
            Resets in {countdown(Date.parse(reset) - now)}
            {compact ? null : ` · ${formatDateTime(reset)}`}
          </time>
        ) : null}
        {updated ? (
          <time dateTime={updated} title={formatDateTime(updated)}>
            Updated {formatRelativeTime(updated, now)}
          </time>
        ) : null}
      </div>
      {report.message ? <p className="wrap-anywhere text-muted">{report.message}</p> : null}
    </div>
  );
}

export function PlanLimits({
  limits,
  now,
  compact = false,
}: {
  limits: readonly Limit[];
  now: number;
  compact?: boolean;
}) {
  return (
    <section aria-label="Subscription limits" className="flex flex-col gap-3">
      <h2 className="text-sm font-semibold">Subscription limits</h2>
      {limits.length === 0 ? (
        <p className="text-sm text-muted">Waiting for the agent to report current limits.</p>
      ) : (
        <div
          className={cx(
            "grid gap-4",
            !compact && "grid-cols-[repeat(auto-fit,minmax(min(100%,18rem),1fr))] gap-x-8",
          )}
        >
          {limits.map((limit) => (
            <WindowMeter key={limit.report.limit ?? ""} limit={limit} now={now} compact={compact} />
          ))}
        </div>
      )}
    </section>
  );
}
