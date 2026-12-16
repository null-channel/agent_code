// The shell's keys and commands that hold on every route (docs/keyboard.md 3.1 and 3.10):
// the session switcher (`gs`, `:sessions`), the next and previous session in the sidebar's
// order (`]s` `[s`), the session before this one (`<C-^>`), a new session (`gn`, `:new`),
// switching server (`:connect`), Settings > Computers (`:computers`), the project's page (`:project`) and its trust (`:trust`,
// `:untrust`), and which side the sidebar is on (`:sidebar`). On a narrow window, where the
// sidebar is a drawer, the key towards its side opens it when no pane lies that way: `l`
// with the sidebar on the right, `h` with it on the left. Mounted once by the frame; it
// draws only the dialogs these open.

import type { ServerView } from "@agentcode/client";
import type { Project, ProjectId, SessionSummary } from "@agentcode/protocol";
import { useEffect, useRef, useState } from "react";
import { useApp, useServerView, useStore } from "../../common/hooks/app";
import { focusMainArea, isRendered } from "../../common/hooks/focus";
import { defineKeys, KEY_ATTRS, useKeys } from "../../common/hooks/keys";
import { MEDIUM_SCREEN, useMediaQuery } from "../../common/hooks/media";
import { QUESTIONS } from "../../common/questions";
import { useTrust } from "../../common/trust/context";
import { RevokeTrustDialog } from "../../common/trust/TrustBanner";
import { needsTrust } from "../../common/trust/trust";
import { matchPath, navigate, pathOf, usePath } from "../router";
import { useChatProjects } from "../sidebar/chat-projects";
import { NewSessionDialog } from "../sidebar/NewSessionDialog";
import { SessionCycle } from "./SessionCycle";
import { SessionSwitcher } from "./SessionSwitcher";
import { attentionQueue, sidebarOrder, stepAttention, stepSession } from "./sessions";

export const SHELL_KEYS = defineKeys({
  section: "Sessions",
  keys: {
    gb: "Show or hide the project sidebar",
    "]m": "Switch to the next saved server",
    "[m": "Switch to the previous saved server",
    gs: "Session switcher: type to filter, Enter opens",
    "]s": "Next session in the sidebar",
    "[s": "Previous session in the sidebar",
    "]a": "Next session needing attention (errors, requests, then unread results)",
    "[a": "Previous session needing attention",
    "<C-^>": "The session you were in before this one",
    gn: "New session",
    l: "On a narrow window: open the sidebar, when it is on the right",
    h: "On a narrow window: open the sidebar, when it is on the left",
  },
  commands: {
    ask: "Ask a question without a project or tools",
    new: { args: "[agent]", help: "New session, with that agent chosen" },
    sessions: { args: "[text]", help: "The session switcher, filtered" },
    connect: { args: "[server]", help: "Switch to a saved server" },
    computers: "The other computers this server connects to (Settings)",
    project: "Open the project's page (Ctrl-O to go back)",
    trust: "Trust the project (shows what it would load)",
    untrust: "Withdraw the project's trust (asks first)",
    sidebar: { args: "[left|right]", help: "Which side the sidebar is on" },
  },
});

export interface ShellKeysProps {
  /** The session the main area shows. */
  readonly openSessionId: string | null;
  /** Whether the phone's sidebar drawer is open. */
  readonly drawer: boolean;
  readonly toggleColumn: () => void;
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

/**
 * Whether a shown pane lies before `el` (where the engine's `h` would go) or after it (its
 * `l`).
 */
function paneBeside(el: Element | null, where: "before" | "after"): boolean {
  const all = Array.from(document.querySelectorAll<HTMLElement>(`[${KEY_ATTRS.pane}]`)).filter(
    (p) => p.closest('[hidden], [inert], [aria-hidden="true"]') === null && isRendered(p),
  );
  const leaves = all.filter((p) => !all.some((q) => q !== p && p.contains(q)));
  if (el === null) return false;
  const mask =
    where === "before" ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
  return leaves.some((p) => !p.contains(el) && (el.compareDocumentPosition(p) & mask) !== 0);
}

type Opened =
  | { readonly kind: "switcher"; readonly query: string }
  | { readonly kind: "new"; readonly agent: string | null; readonly project: string | null }
  | { readonly kind: "untrust"; readonly project: Project }
  | null;

export function ShellKeys({ openSessionId, drawer, setDrawer, toggleColumn }: ShellKeysProps) {
  const { servers, layout, serverSessions } = useApp();
  const saved = useStore(servers);
  const side = useStore(layout).sidebar;
  const view = useServerView();
  const { index: chats } = useChatProjects();
  const path = usePath();
  const { openTrust } = useTrust();
  const wide = useMediaQuery(MEDIUM_SCREEN);
  const [opened, setOpened] = useState<Opened>(null);

  // The session shown before this one, for `<C-^>`.
  const shown = useRef(openSessionId);
  const before = useRef<string | null>(null);
  const lastAttention = useRef<SessionSummary | null>(null);
  useEffect(() => {
    if (openSessionId === shown.current) return;
    if (lastAttention.current?.id !== openSessionId) lastAttention.current = null;
    if (shown.current !== null) before.current = shown.current;
    shown.current = openSessionId;
  }, [openSessionId]);

  const step = (n: number, say: (t: string) => void) => {
    const next = stepSession(sidebarOrder(view, chats), openSessionId, n);
    if (next === null) say("No sessions");
    else if (next.id !== openSessionId) navigate(pathOf("s", next.id));
  };
  const attention = (n: number, say: (t: string) => void) => {
    const next = stepAttention(
      attentionQueue(sidebarOrder(view, chats), serverSessions.reviews.pending.getSnapshot()),
      openSessionId,
      lastAttention.current,
      n,
    );
    if (next === null) return say("Nothing needs your attention");
    lastAttention.current = next;
    navigate(pathOf("s", next.id));
  };
  const stepMachine = (offset: number, say: (message: string) => void) => {
    const { servers: list, currentId } = saved;
    if (list.length < 2) return say("No other saved server");
    const index = list.findIndex((s) => s.id === currentId);
    const next = list.at((index + offset) % list.length);
    if (next) servers.setCurrent(next.id);
  };
  const here = () => projectHere(path, view);
  const newSession = (agent: string | null) =>
    setOpened({ kind: "new", agent, project: here()?.id ?? null });

  // Only from the main area, and only when no pane of it lies that way: the sidebar is the
  // outermost pane on its side.
  const openDrawer = (target: Element | null, where: "before" | "after"): boolean => {
    const main = document.querySelector("[data-main-area]");
    const inMain = target === null || target === document.body || main?.contains(target);
    if (inMain !== true || paneBeside(target, where)) return false;
    setDrawer(true);
    return true;
  };

  useKeys(SHELL_KEYS, {
    keys: {
      gb: () => (wide ? toggleColumn() : setDrawer(!drawer)),
      "]m": ({ count, say }) => stepMachine(count ?? 1, say),
      "[m": ({ count, say }) => stepMachine(-(count ?? 1), say),
      gs: () => setOpened({ kind: "switcher", query: "" }),
      "]s": ({ count, say }) => step(count ?? 1, say),
      "[s": ({ count, say }) => step(-(count ?? 1), say),
      "]a": ({ count, say }) => attention(count ?? 1, say),
      "[a": ({ count, say }) => attention(-(count ?? 1), say),
      "<C-^>": ({ say }) => {
        const id = before.current;
        if (id === null || id === openSessionId) say("No session before this one");
        else navigate(pathOf("s", id));
      },
      gn: () => newSession(null),
      l: {
        when: () => !wide && !drawer && side === "right",
        run: ({ target }) => openDrawer(target, "after"),
      },
      h: {
        when: () => !wide && !drawer && side === "left",
        run: ({ target }) => openDrawer(target, "before"),
      },
    },
    commands: {
      ask: () => navigate(pathOf("p", QUESTIONS)),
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
      computers: () => {
        navigate("/settings/computers");
        // The keys act on the page, also when the cursor was in the list of pages.
        focusMainArea();
      },
      project: ({ say }) => {
        const project = here();
        if (project === null) say("No project here", { error: true });
        else {
          focusMainArea();
          navigate(pathOf("p", project.id), { focusMain: true });
        }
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
      sidebar: {
        run: ({ args, say }) => {
          const want = args.toLowerCase();
          if (want === "") say(`The sidebar is on the ${side}`);
          else if (want === "left" || want === "right") layout.setSidebar(want);
          else say(`Not a side: ${args} (left or right)`, { error: true });
        },
        complete: (argv) => (argv.length === 1 ? ["left", "right"] : []),
      },
    },
  });

  const close = () => setOpened(null);
  if (opened === null) {
    return <SessionCycle openSessionId={openSessionId} lastAttention={lastAttention} />;
  }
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
