// How every agentcode client shows usage (docs/metrics.md section 1). The rules and the
// test vectors are in crates/ac-usage/format-vectors.json; this mirrors the Rust
// formatter in crates/ac-usage/src/format.

import type {
  Billing,
  Changes,
  ContextUsage,
  Cost,
  Durations,
  TokenUsage,
  Usage,
} from "@agentcode/protocol";

/** What a value that is not reported is shown as. Never zero. */
export const DASH = "—";

/** The labels of the six numbers. */
export const USAGE_LABELS = {
  tokens: "Tokens in / out",
  cost: "Cost",
  time: "Time",
  turns: "Turns and tool calls",
  changes: "Changes",
  context: "Context",
} as const;

/** The labels of a cost figure. */
export const COST_LABELS = {
  reported: "reported",
  estimated: "estimated",
  not_available: "not available",
  subscription: "included in subscription",
  mixed: "mixed billing",
} as const;

/** Notes shown with totals. */
export const USAGE_NOTES = {
  context: "Context is the latest value, not a sum.",
  files: "Files changed counts a file once for each turn that touched it.",
  mixed: "Billing differs between the turns in this total.",
} as const;

/** A count as a bigint: negative and non-finite values (which `BigInt` throws on) count as 0. */
function toBig(n: number): bigint {
  return Number.isFinite(n) ? BigInt(Math.max(0, Math.trunc(n))) : 0n;
}

/** An integer with a comma between groups of three digits: `1,234,567`. */
export function formatCount(n: number): string {
  const digits = toBig(n).toString();
  let out = "";
  for (let i = 0; i < digits.length; i++) {
    if (i > 0 && (digits.length - i) % 3 === 0) out += ",";
    out += digits[i];
  }
  return out;
}

const UNITS: readonly [bigint, string][] = [
  [1_000n, "k"],
  [1_000_000n, "M"],
  [1_000_000_000n, "B"],
  [1_000_000_000_000n, "T"],
];

/** A short count: `640`, `1.5k`, `18k`, `1M`, `3.4T`. */
export function formatCompact(value: number): string {
  const n = toBig(value);
  if (n < 1_000n) return n.toString();
  let i = 0;
  for (let j = UNITS.length - 1; j >= 0; j--) {
    if (n >= (UNITS[j] as [bigint, string])[0]) {
      i = j;
      break;
    }
  }
  for (;;) {
    const [u, suffix] = UNITS[i] as [bigint, string];
    const tenths = (n * 10n + u / 2n) / u;
    if (tenths < 100n) {
      return tenths % 10n === 0n
        ? `${tenths / 10n}${suffix}`
        : `${tenths / 10n}.${tenths % 10n}${suffix}`;
    }
    const whole = (n + u / 2n) / u;
    if (whole >= 1_000n && i + 1 < UNITS.length) {
      i += 1;
      continue;
    }
    return `${whole}${suffix}`;
  }
}

/** An amount in dollars: `$0.0421`, `$1.50`, `$1,234.57`, `<$0.0001`. */
export function formatMoney(amount: number): string {
  if (!Number.isFinite(amount)) return DASH;
  if (amount < 0) return `-${formatMoney(-amount)}`;
  const cents = Math.floor(amount * 100 + 0.5);
  if (cents >= 100) {
    return `$${formatCount(Math.floor(cents / 100))}.${String(cents % 100).padStart(2, "0")}`;
  }
  const t = Math.floor(amount * 10_000 + 0.5);
  if (t === 0) return amount === 0 ? "$0.00" : "<$0.0001";
  let frac = String(t).padStart(4, "0");
  while (frac.length > 2 && frac.endsWith("0")) frac = frac.slice(0, -1);
  return `$0.${frac}`;
}

/** `used` as a share of `size`: `5%`, `<1%`, or a dash when `size` is 0. */
export function formatPercent(used: number, size: number): string {
  const s = toBig(size);
  if (s === 0n) return DASH;
  const u = toBig(used);
  const pct = (200n * u + s) / (2n * s);
  return pct === 0n && u > 0n ? "<1%" : `${pct}%`;
}

/** Milliseconds as `0s`, `<1s`, `20s`, `1m 21s`, `1h 5m`. Smaller units are dropped, not rounded. */
export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.trunc(ms));
  if (total === 0) return "0s";
  if (total < 1_000) return "<1s";
  const secs = Math.floor(total / 1_000);
  if (secs < 60) return `${secs}s`;
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  if (m < 60) return s === 0 ? `${m}m` : `${m}m ${s}s`;
  const h = Math.floor(m / 60);
  const mm = m % 60;
  return mm === 0 ? `${h}h` : `${h}h ${mm}m`;
}

function plural(n: number, singular: string, many: string): string {
  return `${formatCount(n)} ${n === 1 ? singular : many}`;
}

const present = <T>(v: T | null | undefined): v is T => v !== undefined && v !== null;

/** A cost figure: the amount alone, its label, and the full text. */
export interface CostView {
  readonly amount: string;
  readonly label: string;
  readonly text: string;
}

function amountText(c: Cost): string {
  const s = formatMoney(c.amount);
  if (c.currency === "USD" || s === DASH) return s;
  return `${c.currency} ${s.replace("$", "")}`;
}

/** A cost (or none) under a billing mode (or none). */
export function formatCost(
  cost: Cost | null | undefined,
  billing: Billing | null | undefined,
): CostView {
  const about = (c: Cost) => `about ${amountText(c)}`;
  if (billing === "subscription") {
    return present(cost)
      ? {
          amount: about(cost),
          label: COST_LABELS.subscription,
          // The figure first: a narrow column then cuts the words, not the figure.
          text: `${about(cost)} at API prices (included in subscription)`,
        }
      : { amount: DASH, label: COST_LABELS.subscription, text: COST_LABELS.subscription };
  }
  if (!present(cost)) return { amount: DASH, label: COST_LABELS.not_available, text: DASH };
  if (billing === "mixed") {
    return {
      amount: about(cost),
      label: COST_LABELS.mixed,
      text: `${about(cost)} (mixed billing)`,
    };
  }
  if (cost.source === "reported") {
    return { amount: amountText(cost), label: COST_LABELS.reported, text: amountText(cost) };
  }
  return { amount: about(cost), label: COST_LABELS.estimated, text: `${about(cost)} (estimated)` };
}

/** `18k in / 2.2k out, 150k cache read, 0 cache write`. */
export function formatTokens(t: TokenUsage | null | undefined): string {
  if (!present(t)) return DASH;
  const c = (n: number | null | undefined) => (present(n) ? formatCompact(n) : DASH);
  let s = `${c(t.input)} in / ${c(t.output)} out`;
  if (present(t.cache_read)) s += `, ${formatCompact(t.cache_read)} cache read`;
  if (present(t.cache_write)) s += `, ${formatCompact(t.cache_write)} cache write`;
  return s;
}

/** `1m 21s (1m 1s working, 20s waiting)`. */
export function formatTime(d: Durations | null | undefined): string {
  if (!present(d)) return DASH;
  return `${formatDuration(d.total)} (${formatDuration(d.working)} working, ${formatDuration(d.waiting)} waiting)`;
}

/** Turns (null for a single turn) and tool calls: `3 turns, 1 tool call`. */
export function formatTurns(
  turns: number | null | undefined,
  toolCalls: number | null | undefined,
) {
  const calls = present(toolCalls) ? plural(toolCalls, "tool call", "tool calls") : undefined;
  if (present(turns)) {
    const t = plural(turns, "turn", "turns");
    return calls === undefined ? `${t}, ${DASH} tool calls` : `${t}, ${calls}`;
  }
  return calls ?? DASH;
}

/** `3 files, +41 -12`. */
export function formatChanges(c: Changes | null | undefined): string {
  if (!present(c)) return DASH;
  return `${plural(c.files, "file", "files")}, +${formatCount(c.added)} -${formatCount(c.removed)}`;
}

/** `5% of 1M`. */
export function formatContext(c: ContextUsage | null | undefined): string {
  if (!present(c) || c.size <= 0) return DASH;
  return `${formatPercent(c.used, c.size)} of ${formatCompact(c.size)}`;
}

/** The six numbers as text. */
export interface UsageView {
  readonly tokens: string;
  readonly cost: string;
  readonly time: string;
  readonly turns: string;
  readonly changes: string;
  readonly context: string;
}

/** Formats a usage record. `turns` is the number of turns in a total, or null for one turn. */
export function formatUsage(usage: Usage, turns: number | null = null): UsageView {
  return {
    tokens: formatTokens(usage.tokens),
    cost: formatCost(usage.cost, usage.billing).text,
    time: formatTime(usage.duration_ms),
    turns: formatTurns(turns, usage.tool_calls),
    changes: formatChanges(usage.changes),
    context: formatContext(usage.context),
  };
}

/** The six numbers as `[label, text]` rows, in display order. */
export function usageRows(view: UsageView): [string, string][] {
  return [
    [USAGE_LABELS.tokens, view.tokens],
    [USAGE_LABELS.cost, view.cost],
    [USAGE_LABELS.time, view.time],
    [USAGE_LABELS.turns, view.turns],
    [USAGE_LABELS.changes, view.changes],
    [USAGE_LABELS.context, view.context],
  ];
}
