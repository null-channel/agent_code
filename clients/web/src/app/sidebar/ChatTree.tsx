import type { SessionSummary } from "@agentcode/protocol";
import { useId, useState } from "react";
import { Button } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { Link } from "../../common/components/Link";
import { Menu } from "../../common/components/Menu";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { activateAttrs, rowAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { useAgentNames } from "../../common/trust/agents";
import { usePath } from "../router";
import { RECENT_SESSION_LIMIT } from "../session/recent";
import { type ChatAction, ChatProjectDialog } from "./ChatProjectDialog";
import { type ChatProject, chatGroups, chatPath, useChatProjects } from "./chat-projects";
import { useFold } from "./folds";
import { SessionRow } from "./SessionRow";

interface ChatProps {
  query: string;
  activeSessionId: string | null;
  onNavigate: (() => void) | undefined;
}

export function ChatTree(props: ChatProps) {
  const info = useConnectionInfo();
  const view = useServerView();
  const chats = useChatProjects();
  const groups = chatGroups(view, props.query, chats.index);
  const [action, setAction] = useState<ChatAction | null>(null);
  const canOperate = info?.scopes.includes("operate") ?? false;
  return (
    <nav aria-label="Text-only chats" className="flex flex-col gap-3">
      {canOperate && (
        <div {...rowAttrs("new-chat")} className="px-3">
          <Link
            to={chatPath("")}
            onClick={props.onNavigate}
            className="flex items-center justify-center gap-2 rounded-md bg-accent px-3 py-2 text-sm font-medium text-accent-fg hover:opacity-90"
          >
            <Icon name="plus" /> Ask a question
          </Link>
        </div>
      )}
      {groups.map(({ project, sessions }) => (
        <ChatFolder
          key={project.id}
          {...props}
          project={project}
          sessions={sessions}
          onAction={setAction}
        />
      ))}
      {!groups.length && (
        <p className="px-4 text-sm text-muted">
          {props.query.trim() ? "No matching chats." : info ? "No chats yet." : "Not connected."}
        </p>
      )}
      {canOperate && (
        <div {...rowAttrs("new-chat-project")} className="px-3">
          <Button
            {...activateAttrs}
            variant="ghost"
            size="sm"
            icon="folder"
            onClick={() => setAction({ kind: "create" })}
          >
            Add chat project
          </Button>
        </div>
      )}
      {chats.temporary && (
        <p role="alert" className="px-4 text-xs text-warn">
          Storage unavailable. Chat organization will only last until this page closes.
        </p>
      )}
      {action && <ChatProjectDialog action={action} close={() => setAction(null)} />}
    </nav>
  );
}

function ChatFolder({
  project,
  sessions,
  activeSessionId,
  query,
  onNavigate,
  onAction,
}: ChatProps & {
  project: ChatProject;
  sessions: SessionSummary[];
  onAction: (action: ChatAction) => void;
}) {
  const info = useConnectionInfo();
  const canOperate = info?.scopes.includes("operate") ?? false;
  const key = `chat:${project.id}`;
  const fold = useFold(info?.server.server.id ?? null, key);
  const agents = useAgentNames(null);
  const searching = !!query.trim();
  const open = searching || !fold.collapsed;
  const shown = searching || fold.showAll ? sessions : sessions.slice(0, RECENT_SESSION_LIMIT);
  const id = useId();
  const path = chatPath(project.id);
  const current = usePath() === path || sessions.some((s) => s.id === activeSessionId);
  return (
    <section aria-label={project.name} data-project-section={key}>
      <div
        {...rowAttrs(`project:${key}`, { copy: project.name })}
        className={cx(
          "flex min-h-9 items-center gap-1 rounded-md pr-1 pl-1.5 hover:bg-raised",
          current && "bg-raised",
        )}
      >
        <button
          type="button"
          aria-expanded={open}
          aria-controls={id}
          aria-label={`Chats in ${project.name}`}
          disabled={searching}
          onClick={() => fold.setCollapsed(!fold.collapsed)}
          className="inline-flex h-5 w-5 items-center justify-center rounded text-muted hover:text-fg"
        >
          <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
        </button>
        <Link
          to={path}
          onClick={onNavigate}
          title={`New chat in ${project.name}`}
          className="flex min-w-0 flex-1 items-center gap-1.5 py-1 text-[15px] font-semibold tracking-wide text-muted uppercase hover:text-fg"
        >
          <Icon name={project.id ? "folder" : "chat"} size={14} className="shrink-0" />
          <span className="truncate">{project.name}</span>
          {!open && <span className="text-xs font-normal">{sessions.length}</span>}
        </Link>
        {project.id && canOperate && (
          <Menu
            label={<Icon name="more" />}
            ariaLabel={`More actions for ${project.name}`}
            align="end"
            triggerClassName="inline-flex h-6 w-6 items-center justify-center rounded text-muted hover:text-fg"
            items={[
              {
                id: "rename",
                label: "Rename project…",
                icon: "edit",
                onSelect: () => onAction({ kind: "rename", project }),
              },
              {
                id: "remove",
                label: "Remove project…",
                icon: "trash",
                onSelect: () => onAction({ kind: "remove", project }),
              },
            ]}
          />
        )}
      </div>
      <div id={id} hidden={!open}>
        {open &&
          (sessions.length ? (
            <ul className="mt-1 flex flex-col">
              {shown.map((s) => (
                <SessionRow
                  key={s.id}
                  session={s}
                  active={s.id === activeSessionId}
                  agentName={agents.get(s.agent_id) ?? s.agent_id}
                  canOperate={canOperate}
                  onMoveChat={() => onAction({ kind: "move", sessionId: s.id })}
                  {...(onNavigate ? { onNavigate } : {})}
                />
              ))}
            </ul>
          ) : (
            <Link
              to={path}
              onClick={onNavigate}
              className="block py-1 pl-8 text-xs text-accent hover:underline"
            >
              Start a chat
            </Link>
          ))}
        {open && !searching && sessions.length > RECENT_SESSION_LIMIT && (
          <div {...rowAttrs(`more:${key}`)}>
            <button
              {...activateAttrs}
              type="button"
              onClick={() => fold.setShowAll(!fold.showAll)}
              className="px-3 py-1 text-xs text-accent hover:underline"
            >
              {fold.showAll ? "Show fewer" : `Show all ${sessions.length}`}
            </button>
          </div>
        )}
      </div>
    </section>
  );
}
