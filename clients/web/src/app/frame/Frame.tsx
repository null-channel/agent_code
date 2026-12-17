// The app frame: the sidebar and the main area, from a phone's width up. On narrow
// screens the sidebar is a drawer opened from the top bar; from `md` up it is a column.
// The sidebar is to the right of the main area or to its left (Settings > Appearance). The
// two are drawn in the order they are seen, so Tab and the Vim keys' `h` and `l` (which go
// by the document's order) move the way the eye does.

import type { SessionId } from "@agentcode/protocol";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { IconButton } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { PanelDivider } from "../../common/components/PanelDivider";
import {
  useApp,
  useConnectionInfo,
  useConnectionStatus,
  useServerView,
  useStore,
} from "../../common/hooks/app";
import { useRouteFocus } from "../../common/hooks/focus";
import { useFocusTrap } from "../../common/hooks/focus-trap";
import { useKeyEngine } from "../../common/hooks/keys";
import { MEDIUM_SCREEN, useMediaQuery } from "../../common/hooks/media";
import { QUESTIONS } from "../../common/questions";
import { BottomLine } from "../../keys/BottomLine";
import { KEY_ATTRS } from "../../keys/dom";
import { ConnectionBanner } from "../connection/ConnectionStatus";
import { ProjectRoute } from "../project/ProjectRoute";
import { matchPath, usePath } from "../router";
import { SessionRoute } from "../session/SessionRoute";
import { SettingsRoute } from "../settings/SettingsRoute";
import { ShellKeys } from "../shell/ShellKeys";
import { Sidebar } from "../sidebar/Sidebar";
import { EmptyState } from "./EmptyState";
import { Navigation } from "./Navigation";
import { SessionSearch } from "./SessionSearch";
import { WaitingBar } from "./WaitingBar";

/** What the main area shows for a path. */
function useMain(
  path: string,
  serverKey: string,
  titleSlot: HTMLDivElement | null,
): { node: ReactNode; sessionId: SessionId | null } {
  const { registry } = useApp();
  const connection = useConnectionInfo();
  const serverView = useServerView();
  if (path === "/") return { node: <EmptyState />, sessionId: null };
  const session = matchPath("/s/:sessionId", path) ?? matchPath("/s/:sessionId/:tab", path);
  if (session !== null) {
    const id = session.sessionId as SessionId;
    return {
      node: (
        <SessionRoute
          key={`${serverKey}:${id}`}
          sessionId={id}
          tab={session.tab}
          titleSlot={titleSlot}
        />
      ),
      sessionId: id,
    };
  }
  const chat = matchPath(`/p/${QUESTIONS}/chat/:folder`, path);
  const project = chat
    ? { projectId: QUESTIONS }
    : (matchPath("/p/:projectId", path) ?? matchPath("/p/:projectId/settings", path));
  if (project !== null) {
    const settings =
      !chat && path.endsWith("/settings") && matchPath("/p/:projectId", path) === null;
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
  const { registry, layout, servers } = useApp();
  const saved = useStore(servers);
  const server = saved.servers.find((s) => s.id === saved.currentId);
  const serverKey = JSON.stringify([server?.id, server?.url]);
  const { sidebar, sidebarVisible } = useStore(layout);
  const right = sidebar === "right";
  const path = usePath();
  const [titleSlot, setTitleSlot] = useState<HTMLDivElement | null>(null);
  const { node, sessionId } = useMain(path, serverKey, titleSlot);
  const keys = useKeyEngine();
  const [query, setQuery] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const drawerSearch = useRef<HTMLInputElement>(null);
  const focusSearchOnOpen = useRef(false);
  const connection = useConnectionInfo();
  // The connection's state, on the frame for whoever drives the page (the browser walks).
  const connectionState = useConnectionStatus().state;
  const serverView = useServerView();
  const owner = sessionId
    ? serverView.sessions.find((s) => s.id === sessionId)?.project_id
    : matchPath("/p/:projectId/*", path)?.projectId;
  useEffect(() => {
    // Following a deep link, :ask or a session switch reveals the right list once.
    void sessionId;
    if (owner) layout.setBar(owner === QUESTIONS ? "chats" : "projects", true);
  }, [owner, layout, sessionId]);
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
    initialFocus: () => (focusSearchOnOpen.current ? drawerSearch.current : drawerPanel.current),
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

  // Wider screens: the sidebar as a column.
  const sidebarColumn = useRef<HTMLElement>(null);
  const toggleColumn = () => {
    const focused = document.activeElement;
    if (
      sidebarColumn.current?.contains(focused) ||
      focused?.getAttribute("aria-controls") === "project-sidebar"
    )
      main.current?.focus();
    layout.setSidebarVisible(!sidebarVisible);
  };
  const column = sidebarVisible ? (
    <aside
      id="project-sidebar"
      ref={sidebarColumn}
      key="sidebar"
      aria-label="Sidebar"
      className={cx(
        "hidden shrink-0 border-line md:block md:w-[var(--panel-sidebar,18rem)] lg:w-[var(--panel-sidebar,20rem)]",
        right ? "border-l" : "border-r",
      )}
      data-testid="sidebar"
      data-side={right ? "right" : "left"}
      {...{ [KEY_ATTRS.pane]: "sidebar" }}
    >
      <Sidebar activeSessionId={sessionId} search={search} query={query} onQuery={setQuery} />
    </aside>
  ) : null;
  const sidebarDivider = sidebarVisible ? (
    <PanelDivider
      key="sidebar-divider"
      panel="sidebar"
      label="Resize project sidebar"
      controls="project-sidebar"
      edge={right ? "left" : "right"}
      minPx={180}
      maxPercent={45}
      className="hidden md:block"
    />
  ) : null;
  const openDrawer = (focusSearch = false) => {
    focusSearchOnOpen.current = focusSearch;
    setDrawer(true);
  };
  const sidebarToggle = (
    <>
      <IconButton
        icon="sidebar"
        label="Open sidebar"
        className={cx("md:hidden", !right && "rotate-180")}
        size="sm"
        onClick={() => openDrawer()}
      />
      <IconButton
        icon="sidebar"
        label={sidebarVisible ? "Hide project sidebar" : "Show project sidebar"}
        className={cx("hidden md:inline-flex", !right && "rotate-180")}
        aria-expanded={sidebarVisible}
        size="sm"
        onClick={toggleColumn}
      />
    </>
  );
  const mainArea = (
    <main
      key="main"
      ref={main}
      tabIndex={-1}
      data-main-area=""
      {...{ [KEY_ATTRS.pane]: "main" }}
      className="flex min-w-0 flex-1 flex-col outline-none"
    >
      <ConnectionBanner />
      <WaitingBar openSessionId={sessionId} />
      <div ref={content} className="min-h-0 flex-1 overflow-y-auto">
        <ErrorBoundary label="This page" resetKeys={[path]}>
          {node}
        </ErrorBoundary>
      </div>
    </main>
  );

  return (
    // The bottom line (the Vim keys' mode and messages) runs under everything; with the keys
    // off it is not drawn.
    <div className="flex h-full min-h-0 flex-col bg-bg text-fg" data-connection={connectionState}>
      <header className="flex shrink-0 items-center gap-1 border-b border-line bg-surface px-2 py-1 sm:gap-2 sm:px-3">
        <Navigation key={serverKey} path={path} />
        {right ? null : sidebarToggle}
        <div ref={setTitleSlot} className="flex min-w-0 flex-1 items-center gap-1">
          {sessionId === null ? (
            <span className="truncate px-1 text-sm font-semibold">agentcode</span>
          ) : null}
        </div>
        <div className="hidden w-44 md:block lg:w-56">
          <SessionSearch
            input={search}
            query={query}
            onQuery={setQuery}
            onFocus={() => {
              if (!sidebarVisible) layout.setSidebarVisible(true);
            }}
            {...(keys.enabled
              ? {
                  onLeave: () => {
                    if (sidebarColumn.current) keys.enterPane(sidebarColumn.current);
                  },
                }
              : {})}
          />
        </div>
        <IconButton
          icon="search"
          label="Search sessions"
          className="md:hidden"
          size="sm"
          onClick={() => openDrawer(true)}
        />
        {right ? sidebarToggle : null}
      </header>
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
            className={cx(
              "relative h-full w-[85vw] max-w-80 border-line shadow-xl outline-none",
              right ? "ml-auto border-l" : "border-r",
            )}
          >
            {drawer ? (
              <Sidebar
                query={query}
                search={drawerSearch}
                onQuery={setQuery}
                activeSessionId={sessionId}
                onNavigate={() => setDrawer(false)}
                onClose={() => setDrawer(false)}
              />
            ) : null}
          </aside>
        </div>
        {/* The column and the main area, in the order they are seen. */}
        {right ? [mainArea, sidebarDivider, column] : [column, sidebarDivider, mainArea]}
        <ShellKeys
          key={serverKey}
          openSessionId={sessionId}
          drawer={drawer}
          setDrawer={(open) => (open ? openDrawer() : setDrawer(false))}
          toggleColumn={toggleColumn}
        />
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
