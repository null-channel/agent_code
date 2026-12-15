import type { SessionSummary } from "@agentcode/protocol";

/** Default number of sessions before expanding a list or searching it. */
export const RECENT_SESSION_LIMIT = 5;

/** The client store orders by creation. Match session/list's activity order here. */
export function byRecentActivity(a: SessionSummary, b: SessionSummary): number {
  const left = a.updated_at ?? a.created_at;
  const right = b.updated_at ?? b.created_at;
  if (left !== right) return left < right ? 1 : -1;
  return a.id < b.id ? 1 : a.id > b.id ? -1 : 0;
}
