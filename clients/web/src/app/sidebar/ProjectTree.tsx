// Projects and their sessions, with live status from the server store, a marker on every
// session waiting for an answer, a quiet marker on a project whose own configuration is not
// loaded (it opens the trust dialog), and search. A project's name opens its page. Each
// session shows its agent's display name as its project sees the agents (a trusted
// project's own agents by the names its files give them).

import type { ServerView } from "@agentcode/client";
import type { Project, SessionSummary } from "@agentcode/protocol";
import { useState } from "react";
import { cx } from "../../common/components/cx";
import { Link } from "../../common/components/Link";
import { RelativeTime } from "../../common/components/RelativeTime";
import { StatusDot, statusLabel } from "../../common/components/StatusBadge";
import { Tooltip } from "../../common/components/Tooltip";
import { formatDateTime } from "../../common/format";
import { Icon } from "../../common/icons/icons";
import { Revealed } from "../../common/text/Revealed";
import { useAgentNames } from "../../common/trust/agents";
import { TrustMarker } from "../../common/trust/TrustBanner";
import { pathOf } from "../router";

const COLLAPSED_LIMIT = 8;

/** The text a session is found by. */
function sessionText(s: SessionSummary, agentName: string | undefined): string {
  return [s.title ?? "", s.id, agentName ?? s.agent_id].join(" ").toLowerCase();
}

export interface ProjectGroup {
  readonly project: Project | null;
  readonly projectId: string;
  readonly sessions: readonly SessionSummary[];
}

/** Groups sessions by project, filtered by `query`. Archived sessions are left out. */
export function groupSessions(view: ServerView, query: string): ProjectGroup[] {
  const q = query.trim().toLowerCase();
  const agents = new Map(view.agents.map((a) => [a.id, a.name]));
  const groups: ProjectGroup[] = [];
  const seen = new Set<string>();
  const matchProject = (p: Project | null) =>
    p !== null && q !== "" && `${p.name} ${p.root}`.toLowerCase().includes(q);
  const filter = (list: readonly SessionSummary[], projectMatches: boolean) =>
    list.filter(
      (s) =>
        !s.archived &&
        (q === "" || projectMatches || sessionText(s, agents.get(s.agent_id)).includes(q)),
    );
  for (const project of view.projects) {
    seen.add(project.id);
    const pm = matchProject(project);
    const sessions = filter(view.sessionsByProject[project.id] ?? [], pm);
    if (q !== "" && !pm && sessions.length === 0) continue;
    groups.push({ project, projectId: project.id, sessions });
  }
  for (const [projectId, list] of Object.entries(view.sessionsByProject)) {
    if (seen.has(projectId)) continue;
    const sessions = filter(list, false);
    if (sessions.length === 0) continue;
    groups.push({ project: null, projectId, sessions });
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
  const groups = groupSessions(view, query);
  if (groups.length === 0) {
    return (
      <p className="px-3 py-2 text-sm text-muted">
        {query.trim() !== ""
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
    <nav aria-label="Projects and sessions" className="flex flex-col gap-3">
      {groups.map((g) => (
        <ProjectSection
          key={g.projectId}
          group={g}
          activeSessionId={activeSessionId}
          expandAll={query.trim() !== ""}
          {...(onNavigate !== undefined ? { onNavigate } : {})}
        />
      ))}
    </nav>
  );
}

function ProjectSection({
  group,
  activeSessionId,
  expandAll,
  onNavigate,
}: {
  group: ProjectGroup;
  activeSessionId: string | null;
  expandAll: boolean;
  onNavigate?: () => void;
}) {
  const [showAll, setShowAll] = useState(false);
  const agents = useAgentNames(group.project);
  const name = group.project?.name ?? "Other sessions";
  const shown = expandAll || showAll ? group.sessions : group.sessions.slice(0, COLLAPSED_LIMIT);
  const waiting = group.sessions.filter((s) => s.status === "waiting").length;
  return (
    <section aria-label={name}>
      <h3
        className="flex items-center gap-1.5 px-3 text-xs font-semibold tracking-wide text-muted uppercase"
        title={group.project?.root}
      >
        <Icon name="folder" size={12} />
        {group.project !== null ? (
          // The directory, which the heading's `title` gives on hover, on keyboard focus too;
          // drawn over the page, so the sidebar's scrolling box neither cuts it nor scrolls.
          <Tooltip
            text={group.project.root}
            focusOnly
            floating
            side="bottom"
            align="start"
            className="flex min-w-0 normal-case"
          >
            <Link
              to={pathOf("p", group.project.id)}
              onClick={onNavigate}
              className="min-w-0 truncate uppercase hover:underline"
            >
              {/* A project's name is its directory's: drawn with hidden characters marked. */}
              <Revealed exact breaks text={name} />
            </Link>
          </Tooltip>
        ) : (
          <span className="truncate">{name}</span>
        )}
        <TrustMarker project={group.project} />
        {waiting > 0 ? (
          <span className="ml-auto rounded-full bg-warn px-1.5 text-[10px] text-bg normal-case">
            {waiting}
          </span>
        ) : null}
      </h3>
      {group.sessions.length === 0 ? (
        <p className="px-3 py-1 text-xs text-muted">No sessions</p>
      ) : (
        <ul className="mt-1 flex flex-col">
          {shown.map((s) => (
            <li key={s.id}>
              <SessionLink
                session={s}
                agentName={agents.get(s.agent_id) ?? s.agent_id}
                active={s.id === activeSessionId}
                {...(onNavigate !== undefined ? { onNavigate } : {})}
              />
            </li>
          ))}
        </ul>
      )}
      {!expandAll && group.sessions.length > COLLAPSED_LIMIT ? (
        <button
          type="button"
          className="px-3 py-1 text-xs text-accent hover:underline"
          onClick={() => setShowAll((v) => !v)}
        >
          {showAll ? "Show fewer" : `Show all ${group.sessions.length}`}
        </button>
      ) : null}
    </section>
  );
}

function SessionLink({
  session,
  agentName,
  active,
  onNavigate,
}: {
  session: SessionSummary;
  agentName: string;
  active: boolean;
  onNavigate?: () => void;
}) {
  const waiting = session.status === "waiting";
  const title = session.title ?? "Untitled session";
  const updated =
    session.updated_at !== undefined && session.updated_at !== null
      ? `Updated ${formatDateTime(session.updated_at)}`
      : null;
  const link = (
    <Link
      to={pathOf("s", session.id)}
      aria-current={active ? "page" : undefined}
      data-session-id={session.id}
      data-status={session.status}
      onClick={onNavigate}
      className={cx(
        "flex items-center gap-2 rounded-md px-3 py-1.5 text-sm hover:bg-raised",
        active && "bg-raised font-medium",
      )}
    >
      <StatusDot status={session.status} />
      <span className="min-w-0 flex-1">
        <span className="block truncate">{title}</span>
        <span className="block truncate text-xs text-muted">
          <Revealed exact breaks text={agentName} /> · <RelativeTime ts={session.updated_at} />
        </span>
      </span>
      <span className="sr-only">{statusLabel(session.status)}</span>
      {waiting ? (
        <span
          className="shrink-0 rounded-full bg-warn px-1.5 py-0.5 text-[10px] font-semibold text-bg"
          title="Waiting for your answer"
          data-testid="waiting-marker"
        >
          Needs answer
        </span>
      ) : null}
    </Link>
  );
  // The full date behind the relative time (its `title` on hover), on keyboard focus too.
  return updated !== null ? (
    <Tooltip text={updated} focusOnly floating side="bottom" align="start" className="block">
      {link}
    </Tooltip>
  ) : (
    link
  );
}
