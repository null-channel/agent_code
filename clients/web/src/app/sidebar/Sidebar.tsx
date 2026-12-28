import { type RefObject, useEffect, useRef, useState } from "react";
import { Button, type ButtonProps, IconButton } from "../../common/components/Button";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { Link } from "../../common/components/Link";
import { useApp, useConnectionInfo, useServerView, useStore } from "../../common/hooks/app";
import { activateAttrs, rowAttrs } from "../../common/hooks/keys";
import { Icon, type IconName } from "../../common/icons/icons";
import { QUESTIONS } from "../../common/questions";
import type { SidebarAction } from "../../extensions/types";
import { SessionSearch } from "../frame/SessionSearch";
import { pathOf, usePath } from "../router";
import { isVisible, settingsPages } from "../settings/SettingsRoute";
import { ThemeMenu } from "../ThemeMenu";
import { AddProjectDialog } from "./AddProjectDialog";
import { ChatTree } from "./ChatTree";
import { chatPath, useChatProjects } from "./chat-projects";
import { NewSessionDialog } from "./NewSessionDialog";
import { ProjectTree } from "./ProjectTree";
import { SidebarBar } from "./SidebarBar";
import { useSidebarKeys } from "./sidebar-keys";

// The resizable bar fits icons, labels, or both as it widens.
function CreationButton({
  icon,
  label,
  ...props
}: ButtonProps & { icon: IconName; label: string }) {
  return (
    <Button {...props} size="sm" className="@max-[19rem]:px-1.5" aria-label={label} title={label}>
      <Icon name={icon} className="@min-[16.75rem]:hidden @min-[22rem]:block" />
      <span className="hidden @min-[16.75rem]:inline">{label}</span>
    </Button>
  );
}

export interface SidebarProps {
  readonly query: string;
  readonly onQuery: (query: string) => void;
  readonly search: RefObject<HTMLInputElement | null>;
  readonly activeSessionId: string | null;
  /** Closes the drawer on phones after navigating. */
  readonly onNavigate?: () => void;
  /** Shown on phones, where the sidebar is a drawer. */
  readonly onClose?: () => void;
}

export function Sidebar({
  activeSessionId,
  onNavigate,
  onClose,
  query,
  onQuery,
  search,
}: SidebarProps) {
  const { registry, layout } = useApp();
  const view = useServerView();
  const info = useConnectionInfo();
  const [dialog, setDialog] = useState<"session" | "project" | null>(null);
  const [action, setAction] = useState<SidebarAction | null>(null);
  const connected = info !== null;
  const root = useRef<HTMLDivElement>(null);
  const { bars, sidebar } = useStore(layout);
  useSidebarKeys(root, search, onClose, sidebar);
  const path = usePath();
  const server = info?.server.server.id;
  // Search reveals both sets of matches without changing saved expansion.
  const { index: chats } = useChatProjects();
  const searching = !!query.trim();
  const [searchBars, setSearchBars] = useState<readonly string[] | null>(null);
  useEffect(() => {
    if (!searching) setSearchBars(null);
  }, [searching]);
  const shown = searching
    ? (searchBars ??
      (view.sessionsByProject[QUESTIONS]?.length || chats.projects.length
        ? ["chats", "projects"]
        : ["projects"]))
    : bars;
  function bar(id: string) {
    const open = shown.includes(id);
    return {
      row: id,
      open,
      toggle: () => {
        if (searching)
          setSearchBars(open ? shown.filter((b) => b !== id) : [...shown, id].slice(-2));
        else layout.setBar(id, !open);
      },
    };
  }
  const settings = settingsPages(registry.settings).filter((p) => isVisible(p, info));
  // Keep the bars in a fixed order. Opening time only decides which section closes next.
  const sections = [
    <SidebarBar
      key="projects"
      name="Projects"
      icon="folder"
      {...bar("projects")}
      actions={
        <div className="flex shrink-0 items-center gap-1.5">
          <CreationButton
            variant="primary"
            icon="plus"
            label="New session"
            disabled={!connected}
            onClick={() => setDialog("session")}
          />
          <div className="flex" {...rowAttrs("add-project")}>
            <CreationButton
              {...activateAttrs}
              icon="folderPlus"
              label="Add project"
              disabled={!connected}
              onClick={() => setDialog("project")}
            />
          </div>
        </div>
      }
    >
      <ProjectTree
        view={view}
        query={query}
        activeSessionId={activeSessionId}
        connected={connected}
        {...(onNavigate !== undefined ? { onNavigate } : {})}
      />
    </SidebarBar>,
    <SidebarBar
      key="chats"
      name="Chats"
      icon="chat"
      {...bar("chats")}
      actions={
        info?.scopes.includes("operate") && !shown.includes("chats") ? (
          <Link
            to={chatPath("")}
            onClick={onNavigate}
            aria-label="Ask a question"
            title="Ask a question"
            className="inline-flex h-8 w-8 items-center justify-center rounded-md hover:bg-raised"
          >
            <Icon name="plus" />
          </Link>
        ) : null
      }
    >
      <ChatTree
        key={server}
        query={query}
        activeSessionId={activeSessionId}
        onNavigate={onNavigate}
      />
    </SidebarBar>,
    ...registry.sidebar.map((a) =>
      a.panel ? (
        <SidebarBar
          key={`action:${a.id}`}
          {...bar(`action:${a.id}`)}
          name={a.label}
          icon={a.icon ?? "chart"}
          to={a.to}
          onNavigate={onNavigate}
        >
          <ErrorBoundary label={a.label}>
            <a.panel connection={info} serverView={view} />
          </ErrorBoundary>
          {a.to && (
            <div {...rowAttrs(`open:${a.id}`)} className="mt-3 px-4">
              <Link
                to={a.to}
                onClick={onNavigate}
                className="inline-flex items-center gap-1.5 text-sm text-accent hover:underline"
              >
                Open {a.label} <Icon name="move" size={14} />
              </Link>
            </div>
          )}
        </SidebarBar>
      ) : (
        <div
          key={`action:${a.id}`}
          className="shrink-0 border-t border-line p-2"
          {...rowAttrs(`action:${a.id}`, { copy: a.label })}
        >
          {a.to !== undefined ? (
            <Link
              to={a.to}
              onClick={onNavigate}
              className="flex items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-raised"
            >
              {a.icon !== undefined ? <Icon name={a.icon} /> : null}
              {a.label}
            </Link>
          ) : (
            <button
              {...activateAttrs}
              type="button"
              onClick={() => setAction(a)}
              className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-raised"
            >
              {a.icon !== undefined ? <Icon name={a.icon} /> : null}
              {a.label}
            </button>
          )}
        </div>
      ),
    ),
    <SidebarBar
      key="settings"
      name="Settings"
      icon="settings"
      {...bar("settings")}
      to="/settings"
      onNavigate={onNavigate}
      actions={<ThemeMenu above={!shown.includes("settings")} />}
    >
      <nav aria-label="Settings shortcuts" className="flex flex-col gap-0.5 px-2">
        {settings.map((page) => {
          const to = pathOf("settings", page.id);
          return (
            <div key={page.id} {...rowAttrs(`settings:${page.id}`, { copy: page.title })}>
              <Link
                to={to}
                aria-current={path === to ? "page" : undefined}
                onClick={onNavigate}
                className="block truncate rounded-md px-2 py-1.5 text-sm hover:bg-raised aria-[current=page]:bg-raised aria-[current=page]:font-medium"
              >
                {page.title}
              </Link>
            </div>
          );
        })}
      </nav>
    </SidebarBar>,
  ];
  return (
    <div ref={root} className="flex h-full flex-col overflow-y-auto bg-surface">
      {onClose && (
        <div className="flex shrink-0 items-center gap-1 border-b border-line p-2">
          <div className="min-w-0 flex-1">
            <SessionSearch input={search} query={query} onQuery={onQuery} />
          </div>
          <IconButton icon="close" label="Close sidebar" size="sm" onClick={onClose} />
        </div>
      )}
      <div className="mt-auto" />
      {sections}
      <NewSessionDialog open={dialog === "session"} onClose={() => setDialog(null)} />
      <AddProjectDialog open={dialog === "project"} onClose={() => setDialog(null)} />
      {action?.dialog !== undefined ? (
        <ErrorBoundary label={`"${action.label}"`}>
          <action.dialog close={() => setAction(null)} connection={info} serverView={view} />
        </ErrorBoundary>
      ) : null}
    </div>
  );
}
