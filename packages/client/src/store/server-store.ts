// The server store: projects, sessions by project with their status, and agents with
// their availability, from the list methods and the server-wide feed (`server/subscribe`).
// Server events are ephemeral, so after a reconnect the client lists everything again.

import type {
  AgentInfo,
  AnyEvent,
  Event,
  Project,
  ProjectId,
  SessionId,
  SessionSummary,
} from "@agentcode/protocol";
import { isKnownEvent } from "@agentcode/protocol";
import { sameElements, share } from "./share.js";
import { type ReadableStore, ValueStore } from "./store.js";

/** The server-wide view. Immutable; parts keep their identity until their content changes. */
export interface ServerView {
  /**
   * `empty` before anything was loaded, `loading` while (re)loading the lists (what is held
   * may be stale), `synced` once the lists arrived and the feed is live.
   */
  readonly sync: "empty" | "loading" | "synced";
  /** Projects in the order the server lists them; new ones last. */
  readonly projects: readonly Project[];
  /** Every held session summary, newest first (by `created_at`, then id). */
  readonly sessions: readonly SessionSummary[];
  /** The same summaries by project id, newest first. */
  readonly sessionsByProject: Readonly<Record<ProjectId, readonly SessionSummary[]>>;
  /** Agents in the order the server lists them; new ones last. */
  readonly agents: readonly AgentInfo[];
}

export function emptyServerView(): ServerView {
  return { sync: "empty", projects: [], sessions: [], sessionsByProject: {}, agents: [] };
}

function newestFirst(a: SessionSummary, b: SessionSummary): number {
  if (a.created_at !== b.created_at) return a.created_at < b.created_at ? 1 : -1;
  return a.id < b.id ? 1 : a.id > b.id ? -1 : 0;
}

/** Sets the sessions, re-sorting and regrouping, sharing what did not change. */
function withSessions(view: ServerView, sessions: readonly SessionSummary[]): ServerView {
  const sorted = sameElements(view.sessions, [...sessions].sort(newestFirst));
  if (sorted === view.sessions) return view;
  const groups: Record<string, SessionSummary[]> = {};
  for (const s of sorted) {
    const list = groups[s.project_id] ?? [];
    list.push(s);
    groups[s.project_id] = list;
  }
  const byProject: Record<string, readonly SessionSummary[]> = {};
  let sameGroups = Object.keys(groups).length === Object.keys(view.sessionsByProject).length;
  for (const [id, list] of Object.entries(groups)) {
    const prev = view.sessionsByProject[id as ProjectId];
    const shared = prev === undefined ? list : sameElements(prev, list);
    if (shared !== prev) sameGroups = false;
    byProject[id] = shared;
  }
  return {
    ...view,
    sessions: sorted,
    sessionsByProject: sameGroups ? view.sessionsByProject : byProject,
  };
}

function upsertBy<T extends { id: string }>(list: readonly T[], value: T): readonly T[] {
  const i = list.findIndex((x) => x.id === value.id);
  if (i < 0) return [...list, value];
  const shared = share(list[i] as T, value);
  if (shared === list[i]) return list;
  const out = list.slice();
  out[i] = shared;
  return out;
}

function removeBy<T extends { id: string }>(list: readonly T[], id: string): readonly T[] {
  const out = list.filter((x) => x.id !== id);
  return out.length === list.length ? list : out;
}

/** Applies one server-scope event. Session events and unknown types change nothing. */
export function applyServerEvent(view: ServerView, ev: AnyEvent): ServerView {
  if (!isKnownEvent(ev)) return view;
  try {
    return applyKnown(view, ev);
  } catch {
    return view;
  }
}

function applyKnown(view: ServerView, ev: Event): ServerView {
  switch (ev.type) {
    case "session.created":
    case "session.changed":
      return withSessions(view, upsertBy(view.sessions, ev.data.session));
    case "session.deleted":
      return withSessions(view, removeBy(view.sessions, ev.data.session.id));
    case "agent.changed": {
      const agents = upsertBy(view.agents, ev.data.agent);
      return agents === view.agents ? view : { ...view, agents };
    }
    case "project.changed": {
      const { project, removed } = ev.data;
      const projects = removed
        ? removeBy(view.projects, project.id)
        : upsertBy(view.projects, project);
      return projects === view.projects ? view : { ...view, projects };
    }
    default:
      return view;
  }
}

/** The server store. The client fills it; `getSnapshot` and `subscribe` suit `useSyncExternalStore`. */
export class ServerStore implements ReadableStore<ServerView> {
  private readonly value = new ValueStore<ServerView>(emptyServerView());

  readonly getSnapshot = (): ServerView => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  private update(f: (view: ServerView) => ServerView): void {
    this.value.set(f(this.getSnapshot()));
  }

  /** Applies one `event` notification's params. */
  applyEvent(event: AnyEvent): void {
    this.update((v) => applyServerEvent(v, event));
  }

  /** Marks the view as being (re)loaded. */
  setLoading(): void {
    this.update((v) => (v.sync === "loading" ? v : { ...v, sync: "loading" }));
  }

  /**
   * Replaces everything with freshly listed data and marks the view synced. `after` are
   * server events that arrived while the lists were loading; they are applied again on top
   * of the lists, since a list may have been read before the change an event reports.
   */
  load(
    lists: {
      projects: readonly Project[];
      sessions: readonly SessionSummary[];
      agents: readonly AgentInfo[];
    },
    after: readonly AnyEvent[] = [],
  ): void {
    this.update((v) => {
      const held = new Map(v.sessions.map((s) => [s.id, s]));
      const sessions = lists.sessions.map((s) => {
        const h = held.get(s.id);
        return h === undefined ? s : share(h, s);
      });
      let next = withSessions(v, sessions);
      const projects = share(v.projects, lists.projects);
      const agents = share(v.agents, lists.agents);
      if (projects !== v.projects || agents !== v.agents) next = { ...next, projects, agents };
      for (const ev of after) next = applyServerEvent(next, ev);
      return next.sync === "synced" ? next : { ...next, sync: "synced" };
    });
  }

  /** One held session summary. */
  session(id: SessionId): SessionSummary | undefined {
    return this.getSnapshot().sessions.find((s) => s.id === id);
  }
}
