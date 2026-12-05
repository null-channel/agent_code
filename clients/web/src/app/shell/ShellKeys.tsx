// The shell's keys and commands that hold on every route (docs/keyboard.md 3.1 and 3.10):
// the session switcher (`gs`, `:sessions`), the next and previous session in the sidebar's
// order (`]s` `[s`), the session before this one (`<C-^>`), a new session (`gn`, `:new`),
// switching server (`:connect`), the project's page (`:project`) and its trust (`:trust`,
// `:untrust`). On a narrow window, where the sidebar is a drawer, `h` with no pane to the
// left opens it. Mounted once by the frame; it draws only the dialogs these open.

import type { ServerView } from "@agentcode/client";
import type { Project, ProjectId } from "@agentcode/protocol";
import { useEffect, useRef, useState } from "react";
import { useApp, useServerView, useStore } from "../../common/hooks/app";
import { isRendered } from "../../common/hooks/focus";
import { defineKeys, KEY_ATTRS, useKeys } from "../../common/hooks/keys";
import { MEDIUM_SCREEN, useMediaQuery } from "../../common/hooks/media";
import { useTrust } from "../../common/trust/context";
import { RevokeTrustDialog } from "../../common/trust/TrustBanner";
import { needsTrust } from "../../common/trust/trust";
import { matchPath, navigate, pathOf, usePath } from "../router";
import { NewSessionDialog } from "../sidebar/NewSessionDialog";
import { SessionSwitcher } from "./SessionSwitcher";
import { sidebarOrder, stepSession } from "./sessions";

export const SHELL_KEYS = defineKeys({
  section: "Sessions",
  keys: {
    gs: "Session switcher: type to filter, Enter opens",
    "]s": "Next session in the sidebar",
    "[s": "Previous session in the sidebar",
    "<C-^>": "The session you were in before this one",
    gn: "New session",
    h: "Open the sidebar, on a narrow window",
  },
  commands: {
    new: { args: "[agent]", help: "New session, with that agent chosen" },
    sessions: { args: "[text]", help: "The session switcher, filtered" },
    connect: { args: "[server]", help: "Switch to a saved server" },
    project: "The project's page",
    trust: "Trust the project (shows what it would load)",
    untrust: "Withdraw the project's trust (asks first)",
  },
});

export interface ShellKeysProps {
  /** The session the main area shows. */
  readonly openSessionId: string | null;
  /** Whether the phone's sidebar drawer is open. */
  readonly drawer: boolean;
  readonly setDrawer: (open: boolean) => void;
}

/** The project of the page shown: the session's, or the project page's. */
export function projectHere(path: string, view: ServerView): Project | null {
  const page = matchPath("/p/:projectId", path) ?? matchPath("/p/:projectId/settings", path);
  let id: string | null = page?.projectId ?? null;
  if (id === null) {
    const s = matchPath("/s/:sessionId", path) ?? matchPath("/s/:sessionId/:tab", path);
    if (s === null) return null;
    for (const list of Object.values(view.sessionsByProject)) {
      const found = list?.find((x) => x.id === s.sessionId);
      if (found !== undefined) id = found.project_id;
    }
  }
  return view.projects.find((p) => p.id === id) ?? null;
}

/** Whether a shown pane lies to the left of `el` (where the engine's `h` would go). */
function paneToTheLeft(el: Element | null): boolean {
  const all = Array.from(document.querySelectorAll<HTMLElement>(`[${KEY_ATTRS.pane}]`)).filter(
    (p) => p.closest('[hidden], [inert], [aria-hidden="true"]') === null && isRendered(p),
  );
  const leaves = all.filter((p) => !all.some((q) => q !== p && p.contains(q)));
  if (el === null) return false;
  return leaves.some(
    (p) =>
      !p.contains(el) && (el.compareDocumentPosition(p) & Node.DOCUMENT_POSITION_PRECEDING) !== 0,
  );
}

type Opened =
  | { readonly kind: "switcher"; readonly query: string }
  | { readonly kind: "new"; readonly agent: string | null; readonly project: string | null }
  | { readonly kind: "untrust"; readonly project: Project }
  | null;

export function ShellKeys({ openSessionId, drawer, setDrawer }: ShellKeysProps) {
  const { servers } = useApp();
  const saved = useStore(servers);
  const view = useServerView();
  const path = usePath();
  const { openTrust } = useTrust();
  const wide = useMediaQuery(MEDIUM_SCREEN);
  const [opened, setOpened] = useState<Opened>(null);

  // The session shown before this one, for `<C-^>`.
  const shown = useRef(openSessionId);
  const before = useRef<string | null>(null);
  useEffect(() => {
    if (openSessionId === shown.current) return;
    if (shown.current !== null) before.current = shown.current;
    shown.current = openSessionId;
  }, [openSessionId]);

  const step = (n: number, say: (t: string) => void) => {
    const next = stepSession(sidebarOrder(view), openSessionId, n);
    if (next === null) say("No sessions");
    else if (next.id !== openSessionId) navigate(pathOf("s", next.id));
  };
  const here = () => projectHere(path, view);
  const newSession = (agent: string | null) =>
    setOpened({ kind: "new", agent, project: here()?.id ?? null });

  useKeys(SHELL_KEYS, {
    keys: {
      gs: () => setOpened({ kind: "switcher", query: "" }),
      "]s": ({ count, say }) => step(count ?? 1, say),
      "[s": ({ count, say }) => step(-(count ?? 1), say),
      "<C-^>": ({ say }) => {
        const id = before.current;
        if (id === null || id === openSessionId) say("No session before this one");
        else navigate(pathOf("s", id));
      },
      gn: () => newSession(null),
      h: {
        when: () => !wide && !drawer,
        run: ({ target }) => {
          // Only from the main area: the sidebar is the leftmost pane.
          const main = document.querySelector("[data-main-area]");
          const inMain = target === null || target === document.body || main?.contains(target);
          if (inMain !== true || paneToTheLeft(target)) return false;
          setDrawer(true);
          return true;
        },
      },
    },
    commands: {
      new: {
        run: ({ args }) => {
          if (args === "") return newSession(null);
          const want = args.toLowerCase();
          const agent = view.agents.find(
            (a) => a.id.toLowerCase() === want || a.name.toLowerCase() === want,
          );
          newSession(agent?.id ?? args);
        },
        complete: (argv) => (argv.length === 1 ? view.agents.map((a) => a.id) : []),
      },
      sessions: ({ args }) => setOpened({ kind: "switcher", query: args }),
      connect: {
        run: ({ args, say }) => {
          if (args === "") return navigate("/settings/servers");
          const want = args.toLowerCase();
          const server =
            saved.servers.find((s) => s.id === args || s.name.toLowerCase() === want) ??
            saved.servers.find((s) => s.name.toLowerCase().startsWith(want));
          if (server === undefined) say(`No saved server: ${args}`, { error: true });
          else if (server.id === saved.currentId) say(`Already on ${server.name}`);
          else servers.setCurrent(server.id);
        },
        complete: (argv) => (argv.length === 1 ? saved.servers.map((s) => s.name) : []),
      },
      project: ({ say }) => {
        const project = here();
        if (project === null) say("No project here", { error: true });
        else navigate(pathOf("p", project.id));
      },
      trust: ({ say }) => {
        const project = here();
        if (project === null) say("No project here", { error: true });
        else if (project.trusted === true) say("Already trusted");
        else if (!needsTrust(project)) say("Nothing to trust: no configuration of its own");
        else openTrust(project.id as ProjectId);
      },
      untrust: ({ say }) => {
        const project = here();
        if (project === null) say("No project here", { error: true });
        else if (project.trusted !== true) say("Not trusted");
        else setOpened({ kind: "untrust", project });
      },
    },
  });

  const close = () => setOpened(null);
  if (opened === null) return null;
  switch (opened.kind) {
    case "switcher":
      return <SessionSwitcher initial={opened.query} onClose={close} />;
    case "new":
      return (
        <NewSessionDialog
          open
          onClose={close}
          projectId={opened.project as ProjectId | null}
          agentId={opened.agent}
        />
      );
    case "untrust":
      return <RevokeTrustDialog project={opened.project} onClose={close} />;
  }
}
