// The server store: projects, sessions by project with their status, agents with their
// availability and the machines this server relays, from the list methods and the
// server-wide feed (`server/subscribe`). Server events are ephemeral, so after a reconnect
// the client lists everything again.

import type {
  AgentInfo,
  AnyEvent,
  Event,
  Machine,
  Project,
  ProjectId,
  Session,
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
  /**
   * Projects in the server's order (`projectOrder`): by `position`, lowest first, then those
   * without a position by name, ties by id. Re-sorted on every load and every change, so a
   * project's new position moves it. Archived projects are included: consumers filter.
   */
  readonly projects: readonly Project[];
  /** Every held session summary, newest first (by `created_at`, then id). */
  readonly sessions: readonly SessionSummary[];
  /** The same summaries by project id, newest first. */
  readonly sessionsByProject: Readonly<Record<ProjectId, readonly SessionSummary[]>>;
  /** Agents in the order the server lists them; new ones last. */
  readonly agents: readonly AgentInfo[];
  /**
   * The machines this server relays, in the order `machine/list` gives (the order they were
   * added; new ones last), kept current from `machine.changed`. Empty when the server does
   * not relay machines. This server's own computer is not among them.
   */
  readonly machines: readonly Machine[];
}

export function emptyServerView(): ServerView {
  return {
    sync: "empty",
    projects: [],
    sessions: [],
    sessionsByProject: {},
    agents: [],
    machines: [],
  };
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

/**
 * Orders two strings as the server does (Rust's `str` ordering): by Unicode code point, so
 * by UTF-8 bytes. Not a locale comparison, and not UTF-16 code units either, which put
 * characters outside the Basic Multilingual Plane before U+E000 to U+FFFF.
 */
export function compareCodePoints(a: string, b: string): number {
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    const ca = a.codePointAt(i) ?? 0;
    const cb = b.codePointAt(j) ?? 0;
    if (ca !== cb) return ca < cb ? -1 : 1;
    i += ca > 0xffff ? 2 : 1;
    j += cb > 0xffff ? 2 : 1;
  }
  const restA = a.length - i;
  const restB = b.length - j;
  return restA === restB ? 0 : restA < restB ? -1 : 1;
}

/**
 * The server's project order (`project/list`): by `position`, lowest first; projects
 * without one after those with one, by name; ties by id.
 */
export function projectOrder(a: Project, b: Project): number {
  const pa = typeof a.position === "number" ? a.position : null;
  const pb = typeof b.position === "number" ? b.position : null;
  if (pa !== null && pb !== null && pa !== pb) return pa < pb ? -1 : 1;
  if (pa !== null && pb === null) return -1;
  if (pa === null && pb !== null) return 1;
  return compareCodePoints(a.name, b.name) || compareCodePoints(a.id, b.id);
}

/** `list` in the server's order; the same array when it already is. */
function sortProjects(list: readonly Project[]): readonly Project[] {
  return sameElements(list, [...list].sort(projectOrder));
}

/** The fields of a `Session` that a summary holds. */
function summaryOf(s: Session): SessionSummary {
  const out: SessionSummary = {
    id: s.id,
    project_id: s.project_id,
    agent_id: s.agent_id,
    archived: s.archived,
    status: s.status,
    created_at: s.created_at,
    updated_at: s.updated_at,
    workspace: s.workspace,
  };
  if (s.title !== undefined) out.title = s.title;
  return out;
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

/** Sets projects and sessions from lists, sharing whatever did not change. */
function withLists(
  view: ServerView,
  lists: { projects: readonly Project[]; sessions: readonly SessionSummary[] },
): ServerView {
  const held = new Map(view.sessions.map((s) => [s.id, s]));
  const sessions = lists.sessions.map((s) => {
    const h = held.get(s.id);
    return h === undefined ? s : share(h, s);
  });
  const next = withSessions(view, sessions);
  const projects = sortProjects(share(view.projects, lists.projects));
  return projects === next.projects ? next : { ...next, projects };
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
      // CONTRACT: the server uses the open availability enum for removal.
      const agents =
        ev.data.agent.availability === "removed"
          ? removeBy(view.agents, ev.data.agent.id)
          : upsertBy(view.agents, ev.data.agent);
      return agents === view.agents ? view : { ...view, agents };
    }
    case "project.changed": {
      const { project, removed } = ev.data;
      const projects = removed
        ? removeBy(view.projects, project.id)
        : upsertBy(view.projects, project);
      const sorted = projects === view.projects ? projects : sortProjects(projects);
      return sorted === view.projects ? view : { ...view, projects: sorted };
    }
    case "machine.changed": {
      const { machine, removed } = ev.data;
      const machines = removed
        ? removeBy(view.machines, machine.id)
        : upsertBy(view.machines, machine);
      return machines === view.machines ? view : { ...view, machines };
    }
    default:
      return view;
  }
}

/**
 * Applies the answer to a call that changes what the view holds, so the change shows at
 * once and all together: `project/reorder` (every project, in the new order; its events
 * arrive one project at a time), `project/update` and `project/create` (one project) and
 * `session/update` (one session). The server's events for the same change follow and then change nothing. Any
 * other method changes nothing.
 */
export function applyServerReply(view: ServerView, method: string, result: unknown): ServerView {
  if (result === null || typeof result !== "object") return view;
  const r = result as { projects?: unknown; project?: unknown; session?: unknown };
  try {
    switch (method) {
      case "project/reorder": {
        if (!Array.isArray(r.projects)) return view;
        const projects = sortProjects(share(view.projects, r.projects as Project[]));
        return projects === view.projects ? view : { ...view, projects };
      }
      case "project/create":
      case "project/update": {
        if (r.project === null || typeof r.project !== "object") return view;
        const projects = upsertBy(view.projects, r.project as Project);
        const sorted = projects === view.projects ? projects : sortProjects(projects);
        return sorted === view.projects ? view : { ...view, projects: sorted };
      }
      case "session/update": {
        if (r.session === null || typeof r.session !== "object") return view;
        return withSessions(view, upsertBy(view.sessions, summaryOf(r.session as Session)));
      }
      default:
        return view;
    }
  } catch {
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

  /** Applies a call's answer (`applyServerReply`). */
  applyReply(method: string, result: unknown): void {
    this.update((v) => applyServerReply(v, method, result));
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
      /** Absent: the machines held are kept. */
      machines?: readonly Machine[];
    },
    after: readonly AnyEvent[] = [],
  ): void {
    this.update((v) => {
      let next = withLists(v, lists);
      const agents = share(v.agents, lists.agents);
      const machines =
        lists.machines === undefined ? v.machines : share(v.machines, lists.machines);
      if (agents !== v.agents || machines !== v.machines) next = { ...next, agents, machines };
      for (const ev of after) next = applyServerEvent(next, ev);
      return next.sync === "synced" ? next : { ...next, sync: "synced" };
    });
  }

  /**
   * Replaces the projects and sessions with freshly listed ones, keeping agents, machines
   * and the sync state: what the client does after a machine connected, stopped being
   * connected or was removed. `after` are server events that arrived while listing.
   */
  relist(
    lists: { projects: readonly Project[]; sessions: readonly SessionSummary[] },
    after: readonly AnyEvent[] = [],
  ): void {
    this.update((v) => {
      let next = withLists(v, lists);
      for (const ev of after) next = applyServerEvent(next, ev);
      return next;
    });
  }

  /** One held session summary. */
  session(id: SessionId): SessionSummary | undefined {
    return this.getSnapshot().sessions.find((s) => s.id === id);
  }
}
