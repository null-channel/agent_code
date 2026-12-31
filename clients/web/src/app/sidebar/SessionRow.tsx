// One session in the sidebar: the link that opens it and, beside it (a menu button cannot
// live inside a link), its menu: "Rename…" and "Archive". The menu button shows on the
// active row, on hover or keyboard focus, and always on touch screens.
// The link keeps the attributes other code finds sessions by (`data-session-id`,
// `data-status`, `aria-current`, the waiting marker's test id). Under the title: the agent,
// the computer when the session is on another one ("Codex on laptop"), and when it changed.

import { subagentRuns } from "@agentcode/client";
import type { SessionId, SessionSummary } from "@agentcode/protocol";
import { useRef, useState } from "react";
import { cx } from "../../common/components/cx";
import { Link } from "../../common/components/Link";
import { Menu } from "../../common/components/Menu";
import { RelativeTime } from "../../common/components/RelativeTime";
import { Tooltip } from "../../common/components/Tooltip";
import { formatDateTime } from "../../common/format";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo, useSessionView } from "../../common/hooks/app";
import { rowAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { Revealed } from "../../common/text/Revealed";
import { useWorkflowActivity, WorkflowIndicator } from "../../common/WorkflowActivity";
import { navigate, pathOf } from "../router";
import { useMoveSession } from "../session/MoveSessionDialog";
import { RenameSessionDialog } from "../session/RenameSessionDialog";
import { SessionDot } from "../session/SessionDot";
import { firstControl, focusWhenGone } from "./focus-after";

export interface SessionRowProps {
  readonly session: SessionSummary;
  readonly agentName: string;
  readonly active: boolean;
  /** False when the session's computer is not connected: the row is dimmed. */
  readonly reachable?: boolean;
  /** The session's computer when it is not this one: the row names it. */
  readonly computer?: string | null;
  readonly canOperate: boolean;
  readonly onMoveChat?: () => void;
  readonly onNavigate?: () => void;
}

export function SessionRow({
  session,
  agentName,
  active,
  reachable = true,
  computer = null,
  canOperate,
  onMoveChat,
  onNavigate,
}: SessionRowProps) {
  const info = useConnectionInfo();
  const move = useMoveSession(session);
  const [renaming, setRenaming] = useState(false);
  const archive = useAction();
  const row = useRef<HTMLLIElement>(null);
  const waiting = session.status === "waiting";
  const title = session.title ?? "Untitled session";
  const updated =
    session.updated_at !== undefined && session.updated_at !== null
      ? `Updated ${formatDateTime(session.updated_at)}`
      : null;

  const archiveSession = () => {
    const el = row.current;
    if (info === null || el === null) return;
    // The focus goes to the next session, or the one before, or the project's heading.
    const next = el.nextElementSibling;
    const prev = el.previousElementSibling;
    const section = el.closest("[data-project-section]");
    const stop = focusWhenGone(
      el,
      () => firstControl(next) ?? firstControl(prev) ?? firstControl(section),
    );
    // Archiving the open session leaves it: its project's page is what is left of it.
    const wasOpen = active;
    void archive
      .run(() =>
        info.call("session/update", { session_id: session.id as SessionId, archived: true }),
      )
      .then((ok) => {
        if (!ok) stop();
        else if (wasOpen) navigate(pathOf("p", session.project_id));
      });
  };

  const link = (
    <Link
      to={pathOf("s", session.id)}
      aria-current={active ? "page" : undefined}
      data-session-id={session.id}
      data-status={session.status}
      data-unreachable={reachable ? undefined : ""}
      onClick={onNavigate}
      className={cx(
        "flex min-w-0 flex-1 items-center gap-2 rounded-md py-1.5 pl-3 text-sm",
        !reachable && "opacity-50",
      )}
    >
      <SessionDot session={session} workflowLabelVisible />
      <span className="min-w-0 flex-1">
        <span className="block truncate">{title}</span>
        <span className="block truncate text-xs text-muted">
          <Revealed exact breaks text={agentName} />
          {computer !== null ? <span data-testid="session-computer"> on {computer}</span> : null}
          {" · "}
          <RelativeTime ts={session.updated_at} />
        </span>
        <SidebarWorkflow sessionId={session.id} />
      </span>
      {!reachable && <span className="sr-only">Its computer is not connected</span>}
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

  return (
    <li ref={row} {...rowAttrs(`session:${session.id}`, { copy: title })}>
      <div
        className={cx(
          "group/row flex items-center gap-1 rounded-md pr-1 hover:bg-raised",
          active && "bg-raised font-medium",
        )}
      >
        {/* The full date behind the relative time (its `title` on hover), on keyboard focus too. */}
        {updated !== null ? (
          <Tooltip
            text={updated}
            focusOnly
            floating
            side="bottom"
            align="start"
            className="flex min-w-0 flex-1"
          >
            {link}
          </Tooltip>
        ) : (
          link
        )}
        {canOperate ? (
          <span
            className={cx(
              "mr-2 flex shrink-0",
              !active &&
                "opacity-0 group-hover/row:opacity-100 group-focus-within/row:opacity-100 [@media(hover:none)]:opacity-100",
            )}
          >
            <Menu
              label={<Icon name="more" size={20} strokeWidth={3} />}
              ariaLabel={`More actions for ${title}`}
              align="end"
              triggerClassName="flex size-10 cursor-pointer items-center justify-center rounded-md text-muted hover:bg-surface hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
              items={[
                { id: "rename", label: "Rename…", icon: "edit", onSelect: () => setRenaming(true) },
                ...move.items,
                ...(onMoveChat
                  ? ([
                      {
                        id: "move",
                        label: "Move to chat project…",
                        icon: "move",
                        onSelect: onMoveChat,
                      },
                    ] as const)
                  : []),
                {
                  id: "archive",
                  label: "Archive",
                  icon: "archive",
                  disabled: archive.busy,
                  onSelect: archiveSession,
                },
              ]}
            />
          </span>
        ) : null}
      </div>
      {active && <SessionSubagents sessionId={session.id} onNavigate={onNavigate} />}
      {archive.error !== null ? (
        <p role="alert" className="flex items-start gap-2 px-3 pb-1 text-xs text-danger">
          <span className="min-w-0 flex-1 break-words">{archive.error}</span>
          <button
            type="button"
            className="shrink-0 underline hover:text-fg"
            onClick={archive.clear}
          >
            Dismiss
          </button>
        </p>
      ) : null}
      {move.dialog}
      <RenameSessionDialog
        open={renaming}
        onClose={() => setRenaming(false)}
        sessionId={session.id}
        title={session.title}
      />
    </li>
  );
}

function SidebarWorkflow({ sessionId }: { sessionId: SessionId }) {
  const workflow = useWorkflowActivity(sessionId);
  return workflow && <WorkflowIndicator activity={workflow} />;
}

// Only the selected session shares the route's existing subscription.
// Listing a project must never subscribe to every session in it.
function SessionSubagents({
  sessionId,
  onNavigate,
}: {
  sessionId: SessionId;
  onNavigate: (() => void) | undefined;
}) {
  const runs = subagentRuns(useSessionView(sessionId));
  if (!runs.length) return null;
  const running = runs.filter((r) => r.item.status === "in_progress").length;
  const failed = runs.filter((r) => r.item.status === "failed").length;
  return (
    <div className="ml-5 border-l border-line pl-2" {...rowAttrs(`subagents:${sessionId}`)}>
      <Link
        to={pathOf("s", sessionId, "subagents")}
        onClick={onNavigate}
        className="flex items-center gap-1.5 rounded-md px-2 py-1.5 text-xs text-muted hover:bg-raised hover:text-fg"
      >
        <Icon name="subagent" size={14} />
        {runs.length} {runs.length === 1 ? "subagent" : "subagents"}
        {running > 0 && <span className="text-accent">{running} running</span>}
        {failed > 0 && <span className="text-danger">{failed} failed</span>}
      </Link>
    </div>
  );
}
