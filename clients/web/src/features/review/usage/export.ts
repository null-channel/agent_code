// Export of usage rows as CSV and JSON, built in the browser. Numbers stay raw (no
// formatting), and a number that was not reported is an empty cell in CSV and absent in
// JSON: never zero (docs/metrics.md 1.2).

import type { Usage, UsageGroup, UsageRow } from "@agentcode/protocol";

/** The usage columns, in the order of `usage_turn` (metrics.md 1.3). */
const USAGE_COLUMNS = [
  "tokens_input",
  "tokens_output",
  "tokens_cache_read",
  "tokens_cache_write",
  "tokens_reasoning",
  "cost_amount",
  "cost_currency",
  "cost_source",
  "billing",
  "duration_total_ms",
  "duration_working_ms",
  "duration_waiting_ms",
  "tool_calls",
  "files_changed",
  "lines_added",
  "lines_removed",
  "context_used",
  "context_size",
] as const;

type Cell = string | number | boolean | null | undefined;

function usageCells(u: Usage): Cell[] {
  return [
    u.tokens?.input,
    u.tokens?.output,
    u.tokens?.cache_read,
    u.tokens?.cache_write,
    u.tokens?.reasoning,
    u.cost?.amount,
    u.cost?.currency,
    u.cost?.source,
    u.billing,
    u.duration_ms?.total,
    u.duration_ms?.working,
    u.duration_ms?.waiting,
    u.tool_calls,
    u.changes?.files,
    u.changes?.added,
    u.changes?.removed,
    u.context?.used,
    u.context?.size,
  ];
}

/**
 * One CSV cell (RFC 4180). Text that a spreadsheet would run as a formula (starting with
 * `=`, `+`, `-`, `@`, a tab or a carriage return) gets a leading `'`: labels such as
 * session titles come from agents and are untrusted.
 */
export function csvCell(value: Cell): string {
  if (value === undefined || value === null) return "";
  if (typeof value === "number") return Number.isFinite(value) ? String(value) : "";
  let s = String(value);
  if (/^[=+\-@\t\r]/.test(s)) s = `'${s}`;
  return /[",\r\n]/.test(s) ? `"${s.replaceAll('"', '""')}"` : s;
}

function csv(header: readonly string[], rows: readonly Cell[][]): string {
  return `${[header, ...rows].map((r) => r.map(csvCell).join(",")).join("\r\n")}\r\n`;
}

/** Summary groups (and the total, last, with an empty key) as CSV. */
export function groupsToCsv(
  groupBy: string,
  groups: readonly UsageGroup[],
  total?: UsageGroup,
): string {
  const rows = [...groups, ...(total !== undefined ? [total] : [])].map((g) => [
    total !== undefined && g === total ? "total" : groupBy,
    g.key,
    g.label,
    g.turns,
    ...usageCells(g.usage),
  ]);
  return csv(["group_by", "key", "label", "turns", ...USAGE_COLUMNS], rows);
}

/** Per-turn rows (`usage/turns`) as CSV, one line per row as in `usage_turn`. */
export function turnRowsToCsv(rows: readonly UsageRow[]): string {
  return csv(
    [
      "turn_id",
      "session_id",
      "project_id",
      "agent_id",
      "driver",
      "model",
      "purpose",
      "started_at",
      ...USAGE_COLUMNS,
    ],
    rows.map((r) => [
      r.turn_id,
      r.session_id,
      r.project_id,
      r.agent_id,
      r.driver,
      r.model,
      r.purpose,
      r.started_at,
      ...usageCells(r.usage),
    ]),
  );
}

/** Pretty JSON with a trailing newline. */
export function toJson(value: unknown): string {
  return `${JSON.stringify(value, null, 2)}\n`;
}

/**
 * Saves `text` as a file through a temporary object URL and a download link. Nothing leaves
 * the browser. Returns false when the browser cannot create object URLs.
 */
export function download(filename: string, text: string, type: string): boolean {
  if (typeof URL.createObjectURL !== "function") return false;
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.rel = "noopener";
  a.style.display = "none";
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 0);
  return true;
}
