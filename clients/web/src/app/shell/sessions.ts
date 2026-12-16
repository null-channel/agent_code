// The sessions as the shell's keys see them: in the sidebar's order (for `]s` and `[s`), and
// filtered by what is typed into the session switcher (`gs`, `:sessions`).

import type { ServerView } from "@agentcode/client";
import type { SessionSummary } from "@agentcode/protocol";
import { QUESTIONS } from "../../common/questions";
import { isUnread } from "../connection/session-reviews";
import { byRecentActivity, RECENT_SESSION_LIMIT } from "../session/recent";
import { type ChatIndex, chatGroups } from "../sidebar/chat-projects";
import { groupSessions } from "../sidebar/ProjectTree";

/**
 * Every session the sidebar lists, in its order: the projects in the server's order, each
 * project's sessions as listed. Archived ones are left out, and so are those of archived
 * projects. A folded project's sessions count: folding is how the sidebar looks.
 */
export function sidebarOrder(view: ServerView, chats?: ChatIndex): SessionSummary[] {
  return [...groupSessions(view, ""), ...chatGroups(view, "", chats)].flatMap((g) => g.sessions);
}

/**
 * The session `n` places after `current` in `order` (before it for a negative `n`), stopping
 * at either end. From no session (or one not listed), forward starts at the first and back
 * at the last.
 */
export function stepSession(
  order: readonly SessionSummary[],
  current: string | null,
  n: number,
): SessionSummary | null {
  if (order.length === 0) return null;
  const at = current === null ? -1 : order.findIndex((s) => s.id === current);
  if (at < 0) return (n > 0 ? order[n - 1] : order[order.length + n]) ?? null;
  return order[Math.max(0, Math.min(order.length - 1, at + n))] ?? null;
}

function priority(s: SessionSummary): number {
  if (s.status === "error") return 0;
  if (s.status === "waiting") return 1;
  return 2;
}

function attentionOrder(a: SessionSummary, b: SessionSummary): number {
  return priority(a) - priority(b) || byRecentActivity(b, a);
}

export function attentionQueue(
  sessions: readonly SessionSummary[],
  pending: ReadonlySet<string>,
): SessionSummary[] {
  return sessions
    .filter((s) => s.status === "error" || s.status === "waiting" || isUnread(s, pending))
    .sort(attentionOrder);
}

/** Cycle through the live list. Opening a result marks it read, so keep its
 * former position as the starting point without making it a destination. */
export function stepAttention(
  queue: readonly SessionSummary[],
  current: string | null,
  lastJump: SessionSummary | null,
  n: number,
): SessionSummary | null {
  if (queue.length === 0) return null;
  let at = queue.findIndex((s) => s.id === current);
  if (at < 0) {
    // Start at the gap left by the previous jump, or between the two ends.
    const gap =
      lastJump?.id === current ? queue.findIndex((s) => attentionOrder(s, lastJump) > 0) : 0;
    at = (gap < 0 ? queue.length : gap) - (n > 0 ? 1 : 0);
  }
  return queue.at((at + n) % queue.length) ?? null;
}

export interface SwitcherEntry {
  readonly session: SessionSummary;
  readonly title: string;
  readonly project: string;
  readonly agent: string;
}

/** What the switcher lists: every session the sidebar lists, the latest updated first. */
export function switcherEntries(view: ServerView, chats?: ChatIndex): SwitcherEntry[] {
  const projects = new Map(view.projects.map((p) => [p.id as string, p.name]));
  const folders = new Map(chats?.projects.map((p) => [p.id, p.name]));
  const agents = new Map(view.agents.map((a) => [a.id, a.name]));
  return sidebarOrder(view, chats)
    .map((s) => ({
      session: s,
      title: s.title ?? "Untitled session",
      project:
        s.project_id === QUESTIONS
          ? (folders.get(chats?.assignments.get(s.id) ?? "") ?? "Chats")
          : (projects.get(s.project_id) ?? "Other sessions"),
      agent: agents.get(s.agent_id) ?? s.agent_id,
    }))
    .sort((a, b) => byRecentActivity(a.session, b.session));
}

/**
 * Recent sessions, or every match for a search (title, project, agent or id), case ignored.
 * The order is kept.
 */
export function filterEntries(entries: readonly SwitcherEntry[], query: string): SwitcherEntry[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return entries.slice(0, RECENT_SESSION_LIMIT);
  return entries.filter((e) => {
    const text = `${e.title} ${e.project} ${e.agent} ${e.session.id}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
}
