// One project's folder in the sidebar: its heading (fold control, name, trust marker, the
// counts, the menu) and its sessions. A project here is a repository: the bar stands for
// every checkout of it (`ProjectGroup`), opens the primary checkout's page and lists the
// sessions of all of them. The heading is a bar: a click anywhere on it that is not on the
// fold control or the menu opens the project's page, as its name does, and the bar is
// marked while that page, or a session of the project, is shown. The name is larger than a
// session's title. A session on another computer names it; one whose computer is not
// connected is dimmed.
// Collapsed, it shows only its name, how many sessions it has and how many need an answer. While a search is typed every match shows, collapsed or
// not, and the folder's stored state is left as it was.

import { type ServerView, sessionReachable } from "@agentcode/client";
import type { ProjectId } from "@agentcode/protocol";
import { type HTMLAttributes, type MouseEvent, useId, useRef } from "react";
import { cx } from "../../common/components/cx";
import { Link } from "../../common/components/Link";
import { Menu } from "../../common/components/Menu";
import { Tooltip } from "../../common/components/Tooltip";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";
import { activateAttrs, rowAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { useOtherComputer } from "../../common/run-on/run-on";
import { Revealed } from "../../common/text/Revealed";
import { useAgentNames } from "../../common/trust/agents";
import { TrustMarker } from "../../common/trust/TrustBanner";
import { navigate, pathOf, usePath } from "../router";
import { RECENT_SESSION_LIMIT } from "../session/recent";
import { firstControl, focusWhenGone } from "./focus-after";
import { useFold } from "./folds";
import type { ProjectGroup } from "./ProjectTree";
import { SessionRow } from "./SessionRow";

/** What on a heading takes its own clicks: the fold control, the name's link, the menu. */
const OWN_CONTROLS = 'a, button, [role="menu"], [role="menuitem"], [data-project-menu]';

export interface ProjectSectionProps {
  readonly group: ProjectGroup;
  /** The server view, for whether a session's computer is connected. */
  readonly view: ServerView;
  /** The project of the open session: when it is one of the group's, the bar is marked. */
  readonly activeProjectId: string | null;
  /** The server the folds are kept for; null until connected. */
  readonly server: string | null;
  readonly activeSessionId: string | null;
  readonly searching: boolean;
  readonly canOperate: boolean;
  /** Its place among the projects a person arranges; null for "Other sessions". */
  readonly position: { readonly index: number; readonly count: number } | null;
  /** Moves the group, by its key. */
  readonly onMove: (key: string, delta: -1 | 1) => void;
  /** Why moving this project failed. */
  readonly orderError: string | null;
  readonly clearOrderError: () => void;
  /** Where a dragged heading would land, drawn as a line. */
  readonly marker: "before" | "after" | null;
  /** Dragging this heading; null when it cannot be dragged. */
  readonly drag: {
    readonly dragging: boolean;
    readonly onStart: () => void;
    readonly onEnd: () => void;
  } | null;
  /** The drop target's handlers, while a heading is dragged. */
  readonly sectionProps: Pick<HTMLAttributes<HTMLElement>, "onDragOver" | "onDrop">;
  readonly onNavigate?: () => void;
}

export function ProjectSection({
  group,
  view,
  activeProjectId,
  server,
  activeSessionId,
  searching,
  canOperate,
  position,
  onMove,
  orderError,
  clearOrderError,
  marker,
  drag,
  sectionProps,
  onNavigate,
}: ProjectSectionProps) {
  const info = useConnectionInfo();
  const fold = useFold(server, group.projectId);
  const agents = useAgentNames(group.project);
  const otherComputer = useOtherComputer();
  const archive = useAction();
  const listId = useId();
  const section = useRef<HTMLElement>(null);
  const { project } = group;
  const name = project?.name ?? "Other sessions";
  // Searching shows every match whatever the folder's state, and does not change it.
  const expanded = searching || !fold.collapsed;
  const showAll = searching || fold.showAll;
  const shown = showAll ? group.sessions : group.sessions.slice(0, RECENT_SESSION_LIMIT);
  const waiting = group.sessions.filter((s) => s.status === "waiting").length;
  const error = archive.error ?? orderError;
  const path = usePath();
  // A checkout's page, or its settings, is what the main area shows.
  const pageShown = group.members.some(
    (p) => path === pathOf("p", p.id) || path === pathOf("p", p.id, "settings"),
  );
  const current =
    pageShown || (activeProjectId !== null && group.members.some((p) => p.id === activeProjectId));

  /** A click on the bar itself: the project's page. Its own controls keep their clicks. */
  const openPage = (e: MouseEvent<HTMLDivElement>) => {
    if (project === null || e.defaultPrevented || e.button !== 0) return;
    if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const target = e.target instanceof Element ? e.target : null;
    if (target?.closest(OWN_CONTROLS) != null) return;
    navigate(pathOf("p", project.id));
    onNavigate?.();
  };

  const archiveProject = () => {
    const el = section.current;
    if (info === null || project === null || el === null) return;
    // The focus goes to the next project's heading, or the one before, or the main area.
    const sections = Array.from(el.parentElement?.children ?? []).filter(
      (c): c is HTMLElement => c instanceof HTMLElement && c.dataset.projectSection !== undefined,
    );
    const i = sections.indexOf(el);
    const next = sections[i + 1];
    const prev = i > 0 ? sections[i - 1] : undefined;
    const stop = focusWhenGone(el, () => firstControl(next) ?? firstControl(prev));
    clearOrderError();
    // Every checkout of the repository: the bar goes when the last one is archived.
    const ids = group.members.map((p) => p.id as ProjectId);
    void archive
      .run(() =>
        Promise.all(
          ids.map((id) => info.call("project/update", { project_id: id, archived: true })),
        ),
      )
      .then((ok) => {
        if (!ok) stop();
      });
  };

  return (
    <section
      ref={section}
      aria-label={name}
      className="relative"
      data-project-section={group.projectId}
      {...sectionProps}
    >
      {marker !== null ? (
        <div
          aria-hidden="true"
          data-testid="drop-marker"
          className={cx(
            "pointer-events-none absolute right-3 left-3 h-0.5 rounded bg-accent",
            marker === "before" ? "-top-2" : "-bottom-2",
          )}
        />
      ) : null}
      {/* The heading is what a pointer drags; the menu is the keyboard's and touch's way. */}
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: the click on the bar is the pointer's larger target for the name's link, which the keyboard has. */}
      {/* biome-ignore lint/a11y/noStaticElementInteractions: dragging is for the pointer only; "Move up" and "Move down" in the menu do the same from the keyboard. */}
      <div
        {...rowAttrs(`project:${group.projectId}`, { copy: name })}
        className={cx(
          "group/heading flex min-h-9 items-center gap-1 rounded-md pr-1 pl-1.5",
          project !== null && "cursor-pointer hover:bg-raised",
          current && "bg-raised",
          drag?.dragging === true && "opacity-50",
        )}
        data-testid="project-heading"
        onClick={project !== null ? openPage : undefined}
        draggable={drag !== null ? true : undefined}
        onDragStart={
          drag !== null
            ? (e) => {
                if (e.dataTransfer != null) {
                  e.dataTransfer.effectAllowed = "move";
                  // Some browsers start a drag only with data set.
                  e.dataTransfer.setData("text/plain", name);
                }
                drag.onStart();
              }
            : undefined
        }
        onDragEnd={drag?.onEnd}
      >
        <button
          type="button"
          className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-muted hover:text-fg focus-visible:outline-2 focus-visible:outline-accent disabled:opacity-50"
          aria-expanded={expanded}
          aria-controls={listId}
          aria-label={`Sessions in ${name}`}
          title={searching ? "Showing what matches the search" : expanded ? "Collapse" : "Expand"}
          disabled={searching}
          onClick={() => fold.setCollapsed(!fold.collapsed)}
        >
          <Icon name={expanded ? "chevronDown" : "chevronRight"} size={12} />
        </button>
        <h3
          className="flex min-w-0 flex-1 items-center gap-1.5 text-base leading-5 font-semibold tracking-wide text-fg uppercase"
          title={project?.root}
        >
          <Icon name="folder" size={18} className="shrink-0 fill-accent/15 text-accent" />
          {project !== null ? (
            // The directory, which the heading's `title` gives on hover, on keyboard focus too;
            // drawn over the page, so the sidebar's scrolling box neither cuts it nor scrolls.
            <Tooltip
              text={project.root}
              focusOnly
              floating
              side="bottom"
              align="start"
              className="flex min-w-0 normal-case"
            >
              <Link
                to={pathOf("p", project.id)}
                onClick={onNavigate}
                aria-current={pageShown ? "page" : undefined}
                className="min-w-0 truncate uppercase hover:underline"
              >
                {/* A project's name is its directory's: drawn with hidden characters marked. */}
                <Revealed exact breaks text={name} />
              </Link>
            </Tooltip>
          ) : (
            <span className="truncate">{name}</span>
          )}
          <TrustMarker project={project} />
          {!expanded ? (
            <span
              className="shrink-0 text-xs font-normal tracking-normal text-muted normal-case"
              data-testid="session-count"
            >
              {group.sessions.length}
              <span className="sr-only">
                {" "}
                {group.sessions.length === 1 ? "session" : "sessions"}
              </span>
            </span>
          ) : null}
          {waiting > 0 ? (
            <span
              className="ml-auto shrink-0 rounded-full bg-warn px-1.5 text-[10px] text-bg normal-case"
              data-testid="project-waiting"
            >
              {waiting}
              <span className="sr-only"> waiting for an answer</span>
            </span>
          ) : null}
        </h3>
        {project !== null ? (
          <span data-project-menu={project.id} className="mr-2 flex shrink-0">
            <Menu
              label={<Icon name="more" size={20} strokeWidth={3} />}
              ariaLabel={`More actions for ${name}`}
              align="end"
              triggerClassName="flex size-10 cursor-pointer items-center justify-center rounded-md text-muted hover:bg-surface hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
              items={[
                {
                  id: "settings",
                  label: "Project settings",
                  icon: "settings",
                  onSelect: () => navigate(pathOf("p", project.id, "settings")),
                },
                // Arranging and archiving change the server's list: not for a read-only client.
                ...(canOperate && position !== null
                  ? ([
                      "separator",
                      {
                        id: "up",
                        label: "Move up",
                        disabled: position.index === 0,
                        onSelect: () => onMove(group.key, -1),
                      },
                      {
                        id: "down",
                        label: "Move down",
                        disabled: position.index >= position.count - 1,
                        onSelect: () => onMove(group.key, 1),
                      },
                      "separator",
                      {
                        id: "archive",
                        label: "Archive project",
                        icon: "archive",
                        disabled: archive.busy,
                        onSelect: archiveProject,
                      },
                    ] as const)
                  : []),
              ]}
            />
          </span>
        ) : null}
      </div>
      {error !== null ? (
        <p role="alert" className="flex items-start gap-2 px-3 pt-1 text-xs text-danger">
          <span className="min-w-0 flex-1 break-words">{error}</span>
          <button
            type="button"
            className="shrink-0 underline hover:text-fg"
            onClick={() => {
              archive.clear();
              clearOrderError();
            }}
          >
            Dismiss
          </button>
        </p>
      ) : null}
      <div id={listId} hidden={!expanded}>
        {!expanded ? null : group.sessions.length === 0 ? (
          <p className="px-3 py-1 text-xs text-muted">No sessions</p>
        ) : (
          <ul className="mt-1 flex flex-col">
            {shown.map((s) => (
              <SessionRow
                key={s.id}
                session={s}
                agentName={agents.get(s.agent_id) ?? s.agent_id}
                active={s.id === activeSessionId}
                reachable={sessionReachable(view, s)}
                computer={otherComputer(s)}
                canOperate={canOperate}
                {...(onNavigate !== undefined ? { onNavigate } : {})}
              />
            ))}
          </ul>
        )}
        {expanded && !searching && group.sessions.length > RECENT_SESSION_LIMIT ? (
          <div {...rowAttrs(`more:${group.projectId}`)}>
            <button
              {...activateAttrs}
              type="button"
              className="px-3 py-1 text-xs text-accent hover:underline"
              onClick={() => fold.setShowAll(!fold.showAll)}
            >
              {fold.showAll ? "Show fewer" : `Show all ${group.sessions.length}`}
            </button>
          </div>
        ) : null}
      </div>
    </section>
  );
}
