// Chat projects are local sidebar folders. Only names and session ids are saved,
// per server. A chat always keeps the same pathless workspace on the server.
import type { ServerView } from "@agentcode/client";
import type { SessionSummary } from "@agentcode/protocol";
import { useMemo, useSyncExternalStore } from "react";
import { useConnectionInfo } from "../../common/hooks/app";
import { QUESTIONS } from "../../common/questions";
import { pathOf } from "../router";
import { byRecentActivity } from "../session/recent";

export interface ChatProject {
  readonly id: string;
  readonly name: string;
}

export interface ChatIndex {
  readonly projects: readonly ChatProject[];
  readonly assignments: ReadonlyMap<string, string>;
}

export const UNGROUPED = { id: "", name: "Ungrouped" };
const EMPTY: ChatIndex = { projects: [], assignments: new Map() };

export function chatPath(id: string) {
  return id ? pathOf("p", QUESTIONS, "chat", id) : pathOf("p", QUESTIONS);
}

function parse(raw: string | null): ChatIndex {
  if (!raw) return EMPTY;
  try {
    const data = JSON.parse(raw);
    const projects: ChatProject[] = [];
    const ids = new Set<string>();
    for (const p of data.projects) {
      if (
        typeof p?.id !== "string" ||
        !p.id ||
        ids.has(p.id) ||
        typeof p.name !== "string" ||
        !p.name.trim()
      )
        continue;
      projects.push({ id: p.id, name: p.name });
      ids.add(p.id);
    }
    const assignments = new Map<string, string>();
    for (const [sid, id] of Object.entries(data.assignments)) {
      if (typeof id === "string" && ids.has(id)) assignments.set(sid, id);
    }
    return { projects, assignments };
  } catch {
    return EMPTY;
  }
}

const listeners = new Set<() => void>();
const unsaved = new Map<string, string>();

export function useChatProjects() {
  const server = useConnectionInfo()?.server.server.id;
  const key = server ? `agentcode.web.chat-projects.v1.${server}` : null;
  const store = useMemo(() => {
    function read() {
      if (!key) return null;
      try {
        return unsaved.get(key) ?? window.localStorage.getItem(key);
      } catch {
        return unsaved.get(key) ?? null;
      }
    }
    function subscribe(listener: () => void) {
      listeners.add(listener);
      const sync = (e: StorageEvent) => {
        if (!e.key || e.key === key) listener();
      };
      window.addEventListener("storage", sync);
      return () => {
        listeners.delete(listener);
        window.removeEventListener("storage", sync);
      };
    }
    function change(update: (current: ChatIndex) => ChatIndex) {
      if (!key) return;
      const next = update(parse(read()));
      const raw = JSON.stringify({
        projects: next.projects,
        assignments: Object.fromEntries(next.assignments),
      });
      try {
        window.localStorage.setItem(key, raw);
        unsaved.delete(key);
      } catch {
        unsaved.set(key, raw);
      }
      for (const listener of listeners) listener();
    }
    return { read, subscribe, change };
  }, [key]);
  const raw = useSyncExternalStore(store.subscribe, store.read, store.read);
  const index = useMemo(() => parse(raw), [raw]);
  return {
    index,
    temporary: key !== null && unsaved.has(key),
    save(project: ChatProject) {
      store.change(({ projects, assignments }) => ({
        projects: projects.some((p) => p.id === project.id)
          ? projects.map((p) => (p.id === project.id ? project : p))
          : [...projects, project],
        assignments,
      }));
    },
    remove(id: string) {
      store.change(({ projects, assignments }) => ({
        projects: projects.filter((p) => p.id !== id),
        assignments: new Map([...assignments].filter(([, v]) => v !== id)),
      }));
    },
    move(sessionId: string, id: string) {
      store.change(({ projects, assignments }) => {
        const next = new Map(assignments);
        if (projects.some((p) => p.id === id)) next.set(sessionId, id);
        else next.delete(sessionId);
        return { projects, assignments: next };
      });
    },
  };
}

export function chatGroups(view: ServerView, query: string, index: ChatIndex = EMPTY) {
  const q = query.trim().toLowerCase();
  const names = new Map(view.agents.map((a) => [a.id, a.name]));
  const groups = new Map<string, SessionSummary[]>();
  for (const s of view.sessionsByProject[QUESTIONS] ?? []) {
    if (s.archived) continue;
    const id = index.assignments.get(s.id) ?? "";
    let list = groups.get(id);
    if (!list) {
      list = [];
      groups.set(id, list);
    }
    list.push(s);
  }
  return [...index.projects, UNGROUPED].flatMap((project) => {
    const all = groups.get(project.id) ?? [];
    if (!project.id && !all.length) return [];
    const match = !q || project.name.toLowerCase().includes(q);
    const sessions = match
      ? all
      : all.filter((s) =>
          [s.title, s.id, names.get(s.agent_id) ?? s.agent_id].join(" ").toLowerCase().includes(q),
        );
    return match || sessions.length ? [{ project, sessions: sessions.sort(byRecentActivity) }] : [];
  });
}
