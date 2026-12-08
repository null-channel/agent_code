// The sidebar: new session, the
// project tree, feature actions, settings and theme. With the Vim keys on, the projects'
// headings, the sessions, Add project, the features' entries and Settings are the rows of
// the sidebar's pane (`sidebar-keys.ts`).

import { type RefObject, useRef, useState } from "react";
import { Button, IconButton } from "../../common/components/Button";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { Link } from "../../common/components/Link";
import { useApp, useConnectionInfo, useServerView, useStore } from "../../common/hooks/app";
import { activateAttrs, rowAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import type { SidebarAction } from "../../extensions/types";
import { SessionSearch } from "../frame/SessionSearch";
import { ThemeMenu } from "../ThemeMenu";
import { AddProjectDialog } from "./AddProjectDialog";
import { NewSessionDialog } from "./NewSessionDialog";
import { ProjectTree } from "./ProjectTree";
import { useSidebarKeys } from "./sidebar-keys";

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
  useSidebarKeys(root, search, onClose, useStore(layout).sidebar);

  return (
    <div ref={root} className="flex h-full flex-col gap-3 bg-surface py-3">
      <div className="flex flex-col gap-2 px-3">
        <div className="flex items-center gap-2">
          <Button
            className="flex-1"
            variant="primary"
            icon="plus"
            onClick={() => setDialog("session")}
            disabled={!connected}
          >
            New session
          </Button>
          {onClose !== undefined ? (
            <IconButton icon="close" label="Close sidebar" size="sm" onClick={onClose} />
          ) : null}
        </div>
        {onClose !== undefined ? (
          <SessionSearch input={search} query={query} onQuery={onQuery} />
        ) : null}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <ProjectTree
          view={view}
          query={query}
          activeSessionId={activeSessionId}
          connected={connected}
          {...(onNavigate !== undefined ? { onNavigate } : {})}
        />
        <div className="mt-3 px-3" {...rowAttrs("add-project")}>
          <Button
            {...activateAttrs}
            variant="ghost"
            size="sm"
            icon="folder"
            onClick={() => setDialog("project")}
            disabled={!connected}
          >
            Add project
          </Button>
        </div>
      </div>
      {registry.sidebar.length > 0 ? (
        <ul className="flex flex-col border-t border-line px-2 pt-2" aria-label="More">
          {registry.sidebar.map((a) => (
            <li key={a.id} {...rowAttrs(`action:${a.id}`, { copy: a.label })}>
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
            </li>
          ))}
        </ul>
      ) : null}
      <div
        className="flex items-center gap-1 border-t border-line px-2 pt-2"
        {...rowAttrs("settings", { copy: "Settings" })}
      >
        <Link
          to="/settings"
          onClick={onNavigate}
          className="flex flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-raised"
        >
          <Icon name="settings" />
          Settings
        </Link>
        <ThemeMenu />
      </div>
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
