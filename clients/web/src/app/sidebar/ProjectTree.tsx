// Projects and their sessions, with live status from the server store, a marker on every
// session waiting for an answer, a quiet marker on a project whose own configuration is not
// loaded (it opens the trust dialog), and search. A project's name opens its page. Each
// session shows its agent's display name as its project sees the agents (a trusted
// project's own agents by the names its files give them).
//
// One bar per repository (`projectGroups` from the client): checkouts of one repository on
// several computers are one project here, with the sessions of all of them, newest first,
// and no computer named. A session whose computer is not connected is dimmed. A project
// without a remote is a group of its own, so against a server without machines every
// project is its own bar, as before.
//
// The projects are in the server's order, which a person changes by dragging a heading or
// with "Move up" and "Move down" in its menu (`project-order.ts`); a group moves with all its
// checkouts. Archived projects are left out with their sessions. Each folder collapses
// (`folds.ts`, kept in this browser).

import {
  projectGroups,
  reorderGroupsParams,
  type ServerView,
  sessionsOfGroup,
} from "@agentcode/client";
import type { Project, SessionSummary } from "@agentcode/protocol";
import { type DragEvent, useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useConnectionInfo } from "../../common/hooks/app";
import { QUESTIONS } from "../../common/questions";
import { byRecentActivity } from "../session/recent";
import { ProjectSection } from "./ProjectSection";
import { moveTo, useProjectOrder } from "./project-order";

/** The text a session is found by. */
function sessionText(s: SessionSummary, agentName: string | undefined): string {
  return [s.title ?? "", s.id, agentName ?? s.agent_id].join(" ").toLowerCase();
}

export interface ProjectGroup {
  /** The project the bar opens: the group's primary checkout; null for "Other sessions". */
  readonly project: Project | null;
  /** That project's id (the folds are kept by it), or the unknown project's. */
  readonly projectId: string;
  /** Stable for the group: its repository's (`groupKeyOf`), or `orphan:<project id>`. */
  readonly key: string;
  /** Every checkout shown under the bar (not archived); empty for "Other sessions". */
  readonly members: readonly Project[];
  readonly sessions: readonly SessionSummary[];
}

/**
 * Groups sessions by repository, filtered by `query`. Archived sessions are left out, and
 * so are archived projects with all their sessions.
 */
export function groupSessions(view: ServerView, query: string): ProjectGroup[] {
  const q = query.trim().toLowerCase();
  const agents = new Map(view.agents.map((a) => [a.id, a.name]));
  const groups: ProjectGroup[] = [];
  const seen = new Set<string>();
  const matchProject = (p: Project) => q !== "" && `${p.name} ${p.root}`.toLowerCase().includes(q);
  const filter = (list: readonly SessionSummary[], projectMatches: boolean) =>
    list
      .filter(
        (s) =>
          !s.archived &&
          (q === "" || projectMatches || sessionText(s, agents.get(s.agent_id)).includes(q)),
      )
      .sort(byRecentActivity);
  for (const g of projectGroups(view)) {
    for (const m of g.members) seen.add(m.project.id);
    if (g.archived) continue;
    const members = g.members.map((m) => m.project).filter((p) => p.archived !== true);
    const primary = g.primary.project.archived === true ? members[0] : g.primary.project;
    if (primary === undefined) continue;
    const ids = new Set<string>(members.map((p) => p.id));
    const all = sessionsOfGroup(view, g);
    const own =
      members.length === g.members.length ? all : all.filter((s) => ids.has(s.project_id));
    const pm = members.some(matchProject);
    const sessions = filter(own, pm);
    if (q !== "" && !pm && sessions.length === 0) continue;
    groups.push({ project: primary, projectId: primary.id, key: g.key, members, sessions });
  }
  for (const [projectId, list] of Object.entries(view.sessionsByProject)) {
    if (projectId === QUESTIONS || seen.has(projectId)) continue;
    const sessions = filter(list ?? [], false);
    if (sessions.length === 0) continue;
    groups.push({ project: null, projectId, key: `orphan:${projectId}`, members: [], sessions });
  }
  return groups;
}

export interface ProjectTreeProps {
  readonly view: ServerView;
  readonly query: string;
  /** The open session, highlighted. */
  readonly activeSessionId: string | null;
  /** Called after a session link is followed (closes the drawer on phones). */
  readonly onNavigate?: () => void;
  /** False until the connection has connected once: nothing is loading meanwhile. */
  readonly connected?: boolean;
}

export function ProjectTree({
  view,
  query,
  activeSessionId,
  onNavigate,
  connected = true,
}: ProjectTreeProps) {
  const info = useConnectionInfo();
  const order = useProjectOrder(view.projects);
  const ordered = useMemo(
    () => (order.projects === view.projects ? view : { ...view, projects: order.projects }),
    [view, order.projects],
  );
  const groups = groupSessions(ordered, query);
  const searching = query.trim() !== "";
  const canOperate = info?.scopes.includes("operate") ?? false;
  const server = info?.server.server.id ?? null;
  // The groups a person arranges, by key: those shown when nothing is searched for.
  const all = projectGroups(ordered);
  const movable = useMemo(() => all.filter((g) => !g.archived).map((g) => g.key), [all]);
  // The project the open session belongs to: its bar is marked.
  const activeProjectId = useMemo(
    () =>
      activeSessionId === null
        ? null
        : (view.sessions.find((s) => s.id === activeSessionId)?.project_id ?? null),
    [view.sessions, activeSessionId],
  );
  const nav = useRef<HTMLElement>(null);

  // After a move the project's menu button keeps the focus, so it can be moved again: the
  // section may have been moved in the page, which drops the focus.
  const focusMenuOf = useRef<string | null>(null);
  useLayoutEffect(() => {
    const id = focusMenuOf.current;
    if (id === null) return;
    focusMenuOf.current = null;
    const holder = Array.from(
      nav.current?.querySelectorAll<HTMLElement>("[data-project-menu]") ?? [],
    ).find((el) => el.dataset.projectMenu === id);
    holder?.querySelector<HTMLElement>("button[aria-haspopup]")?.focus();
  });

  const { reorder } = order;
  /**
   * Asks for the groups in the order `keys`, every checkout of a group together; `key` is
   * the one moved, and the failure is shown on its bar. Archived projects are not named,
   * so they keep their place after the others, as before groups.
   */
  const reorderGroups = useCallback(
    (keys: readonly string[], key: string) => {
      const group = all.find((g) => g.key === key);
      if (group === undefined) return;
      const archived = new Set<string>(
        all.filter((g) => g.archived).flatMap((g) => g.members.map((m) => m.project.id)),
      );
      const ids = reorderGroupsParams(ordered, keys).filter((id) => !archived.has(id));
      const primary = groups.find((g) => g.key === key)?.projectId ?? group.primary.project.id;
      reorder(ids, primary);
      return primary;
    },
    [all, ordered, groups, reorder],
  );
  const move = useCallback(
    (key: string, delta: -1 | 1) => {
      const from = movable.indexOf(key);
      const next = moveTo(movable, from, delta < 0 ? from - 1 : from + 2);
      if (next === null) return;
      const primary = reorderGroups(next, key);
      if (primary !== undefined) focusMenuOf.current = primary;
    },
    [movable, reorderGroups],
  );

  // Dragging a heading with the pointer: `dragging` is the group's key, `gap` where it would
  // go (before the group at that index of `movable`; its length is after the last).
  const [dragging, setDragging] = useState<string | null>(null);
  const [gap, setGap] = useState<number | null>(null);
  const endDrag = () => {
    setDragging(null);
    setGap(null);
  };
  const drop = () => {
    if (dragging !== null && gap !== null) {
      const next = moveTo(movable, movable.indexOf(dragging), gap);
      if (next !== null) reorderGroups(next, dragging);
    }
    endDrag();
  };
  const canDrag = canOperate && !searching;
  const draggingFrom = dragging === null ? -1 : movable.indexOf(dragging);
  // No marker where the drop would change nothing.
  const shownGap = gap === null || gap === draggingFrom || gap === draggingFrom + 1 ? null : gap;

  if (groups.length === 0) {
    return (
      <p className="px-3 py-2 text-sm text-muted">
        {searching
          ? "Nothing matches."
          : view.sync === "synced"
            ? "No projects yet."
            : connected
              ? "Loading…"
              : "Not connected."}
      </p>
    );
  }
  return (
    <nav
      ref={nav}
      aria-label="Projects and sessions"
      className="flex flex-col gap-3"
      onDragLeave={(e) => {
        if (!(e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget))) {
          setGap(null);
        }
      }}
    >
      {groups.map((g) => {
        const index = g.project === null ? -1 : movable.indexOf(g.key);
        const dragProps =
          canDrag && dragging !== null
            ? {
                onDragOver: (e: DragEvent<HTMLElement>) => {
                  if (index < 0) return;
                  e.preventDefault();
                  if (e.dataTransfer != null) e.dataTransfer.dropEffect = "move";
                  const r = e.currentTarget.getBoundingClientRect();
                  setGap(e.clientY < r.top + r.height / 2 ? index : index + 1);
                },
                onDrop: (e: DragEvent<HTMLElement>) => {
                  e.preventDefault();
                  drop();
                },
              }
            : {};
        return (
          <ProjectSection
            key={g.key}
            group={g}
            activeProjectId={activeProjectId}
            view={view}
            server={server}
            activeSessionId={activeSessionId}
            searching={searching}
            canOperate={canOperate}
            position={index < 0 ? null : { index, count: movable.length }}
            onMove={move}
            orderError={order.error?.projectId === g.projectId ? order.error.text : null}
            clearOrderError={order.clearError}
            marker={
              shownGap === null || index < 0
                ? null
                : shownGap === index
                  ? "before"
                  : shownGap === movable.length && index === movable.length - 1
                    ? "after"
                    : null
            }
            drag={
              canDrag && g.project !== null
                ? {
                    dragging: dragging === g.key,
                    onStart: () => setDragging(g.key),
                    onEnd: endDrag,
                  }
                : null
            }
            sectionProps={dragProps}
            {...(onNavigate !== undefined ? { onNavigate } : {})}
          />
        );
      })}
    </nav>
  );
}
