// The app frame: the sidebar and the main area, from a phone's width up. On narrow
// screens the sidebar is a drawer opened from the top bar; from `md` up it is a column.

import type { SessionId } from "@agentcode/protocol";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { IconButton } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { useApp, useConnectionInfo, useServerView } from "../../common/hooks/app";
import { useRouteFocus } from "../../common/hooks/focus";
import { useFocusTrap } from "../../common/hooks/focus-trap";
import { MEDIUM_SCREEN, useMediaQuery } from "../../common/hooks/media";
import { BottomLine } from "../../keys/BottomLine";
import { KEY_ATTRS } from "../../keys/dom";
import { ConnectionBanner, ConnectionIndicator } from "../connection/ConnectionStatus";
import { ProjectRoute } from "../project/ProjectRoute";
import { matchPath, usePath } from "../router";
import { SessionRoute } from "../session/SessionRoute";
import { SettingsRoute } from "../settings/SettingsRoute";
import { ShellKeys } from "../shell/ShellKeys";
import { Sidebar } from "../sidebar/Sidebar";
import { EmptyState } from "./EmptyState";
import { WaitingBar } from "./WaitingBar";

/** What the main area shows for a path. */
function useMain(path: string): { node: ReactNode; sessionId: SessionId | null } {
  const { registry } = useApp();
  const connection = useConnectionInfo();
  const serverView = useServerView();
  if (path === "/") return { node: <EmptyState />, sessionId: null };
  const session = matchPath("/s/:sessionId", path) ?? matchPath("/s/:sessionId/:tab", path);
  if (session !== null) {
    const id = session.sessionId as SessionId;
    return {
      node: <SessionRoute key={id} sessionId={id} tab={session.tab} />,
      sessionId: id,
    };
  }
  const project = matchPath("/p/:projectId", path) ?? matchPath("/p/:projectId/settings", path);
  if (project !== null) {
    const settings = path.endsWith("/settings") && matchPath("/p/:projectId", path) === null;
    return {
      node: (
        <ProjectRoute
          key={`${project.projectId}${settings ? "/settings" : ""}`}
          projectId={project.projectId as string}
          page={settings ? "settings" : undefined}
        />
      ),
      sessionId: null,
    };
  }
  const settings = matchPath("/settings", path) ?? matchPath("/settings/:page", path);
  if (settings !== null) return { node: <SettingsRoute page={settings.page} />, sessionId: null };
  for (const r of registry.routes) {
    const params = matchPath(r.path, path);
    if (params !== null) {
      return {
        node: <r.component params={params} connection={connection} serverView={serverView} />,
        sessionId: null,
      };
    }
  }
  return {
    node: (
      <div className="p-6">
        <h1 className="text-lg font-semibold">Not found</h1>
        <p className="mt-1 text-sm text-muted">Nothing lives at {path}.</p>
      </div>
    ),
    sessionId: null,
  };
}

export function Frame() {
  const { registry } = useApp();
  const path = usePath();
  const { node, sessionId } = useMain(path);
  const connection = useConnectionInfo();
  const serverView = useServerView();
  const [drawer, setDrawer] = useState(false);
  const main = useRef<HTMLElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const drawerPanel = useRef<HTMLElement>(null);
  useRouteFocus(path, main, content);
  // From `md` up the drawer is not drawn (the sidebar is a column): a window made wider
  // closes it, so its focus trap does not hold Tab with nothing on screen to move to.
  const wide = useMediaQuery(MEDIUM_SCREEN);
  useEffect(() => {
    if (wide) setDrawer(false);
  }, [wide]);
  // Focus moves into the open drawer and stays there; Escape closes it, back to its button.
  useFocusTrap(drawer && !wide, drawerPanel, {
    onEscape: () => setDrawer(false),
    initialFocus: () => drawerPanel.current,
  });

  // Close the drawer on navigation.
  useEffect(() => {
    void path;
    setDrawer(false);
  }, [path]);

  useEffect(() => {
    // The session and project pages name themselves.
    if (sessionId !== null || path.startsWith("/p/")) return;
    const route = registry.routes.find((r) => matchPath(r.path, path) !== null);
    document.title = route !== undefined ? `${route.title} · agentcode` : "agentcode";
  }, [path, sessionId, registry.routes]);

  return (
    // The bottom line (the Vim keys' mode and messages) runs under everything; with the keys
    // off it is not drawn.
    <div className="flex h-full min-h-0 flex-col bg-bg text-fg">
      <div className="flex min-h-0 flex-1">
        {/* Phones: the sidebar as a drawer. */}
        <div
          className={cx("fixed inset-0 z-40 md:hidden", drawer ? "block" : "hidden")}
          data-testid="sidebar-drawer"
        >
          <div
            className="absolute inset-0 bg-black/40"
            aria-hidden="true"
            onClick={() => setDrawer(false)}
          />
          <aside
            ref={drawerPanel}
            tabIndex={-1}
            aria-label="Sidebar"
            className="relative h-full w-[85vw] max-w-80 border-r border-line shadow-xl outline-none"
          >
            {drawer ? (
              <Sidebar
                activeSessionId={sessionId}
                onNavigate={() => setDrawer(false)}
                onClose={() => setDrawer(false)}
              />
            ) : null}
          </aside>
        </div>
        {/* Wider screens: the sidebar as a column. */}
        <aside
          aria-label="Sidebar"
          className="hidden w-72 shrink-0 border-r border-line md:block lg:w-80"
          data-testid="sidebar"
          {...{ [KEY_ATTRS.pane]: "sidebar" }}
        >
          <Sidebar activeSessionId={sessionId} />
        </aside>
        <main
          ref={main}
          tabIndex={-1}
          data-main-area=""
          {...{ [KEY_ATTRS.pane]: "main" }}
          className="flex min-w-0 flex-1 flex-col outline-none"
        >
          <div className="flex items-center gap-2 border-b border-line bg-surface px-2 py-1.5 md:hidden">
            <IconButton icon="menu" label="Open sidebar" onClick={() => setDrawer(true)} />
            <span className="text-sm font-semibold">agentcode</span>
            <ConnectionIndicator className="ml-auto max-w-[50%]" />
          </div>
          <ConnectionBanner />
          <WaitingBar openSessionId={sessionId} />
          <div ref={content} className="min-h-0 flex-1 overflow-y-auto">
            <ErrorBoundary label="This page" resetKeys={[path]}>
              {node}
            </ErrorBoundary>
          </div>
        </main>
        <ShellKeys openSessionId={sessionId} drawer={drawer} setDrawer={setDrawer} />
        {registry.global.map((Global, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: the list is fixed at build time.
          <ErrorBoundary key={i} label="A global component" fallback={null}>
            <Global connection={connection} serverView={serverView} openSessionId={sessionId} />
          </ErrorBoundary>
        ))}
      </div>
      <BottomLine />
    </div>
  );
}
