// The phone drawer from the keyboard, against the whole app (the K0b review): Escape in an
// open menu or a search with text inside the drawer is handled there and leaves the drawer
// open; Tab in the theme menu at the drawer's end moves on round the drawer; and a window
// that becomes wide closes the drawer, so its trap no longer holds Tab.

import type { AgentInfo, Project, ProjectId, SessionId, SessionSummary } from "@agentcode/protocol";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MEDIUM_SCREEN } from "../common/hooks/media";
import { CAPS, resetComposerState } from "../features/composer/test-session";
import { FakeServer } from "../test/fake-server";
import { renderApp, savedServer } from "../test/render";

type User = ReturnType<typeof userEvent.setup>;

/** A `matchMedia` whose answers the test sets: every query is false until set. */
function fakeMedia() {
  const lists = new Map<string, { matches: boolean; listeners: Set<() => void> }>();
  const get = (query: string) => {
    let list = lists.get(query);
    if (list === undefined) {
      list = { matches: false, listeners: new Set() };
      lists.set(query, list);
    }
    return list;
  };
  vi.stubGlobal("matchMedia", (query: string) => {
    const list = get(query);
    return {
      media: query,
      get matches() {
        return list.matches;
      },
      addEventListener: (_: string, f: () => void) => list.listeners.add(f),
      removeEventListener: (_: string, f: () => void) => list.listeners.delete(f),
      addListener: (f: () => void) => list.listeners.add(f),
      removeListener: (f: () => void) => list.listeners.delete(f),
    };
  });
  return {
    set(query: string, matches: boolean) {
      const list = get(query);
      list.matches = matches;
      for (const f of list.listeners) f();
    },
  };
}

let media: ReturnType<typeof fakeMedia>;
beforeEach(() => {
  resetComposerState();
  media = fakeMedia();
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const PROJECT: Project = {
  id: "prj_0001" as ProjectId,
  name: "webapp",
  root: "/home/me/webapp",
  git: true,
  created_at: "2026-01-01T00:00:00.000Z",
};

const AGENT: AgentInfo = {
  id: "helper",
  name: "Helper",
  driver: "x",
  availability: "available",
  capabilities: CAPS,
  config: [],
  models: [],
};

const SESSION: SessionSummary = {
  id: "ses_1" as SessionId,
  project_id: PROJECT.id,
  agent_id: "helper",
  archived: false,
  status: "idle",
  title: "Fix the retry test",
  created_at: "2026-01-01T00:00:00.000Z",
  updated_at: "2026-01-01T00:05:00.000Z",
  workspace: { mode: "in_place", path: PROJECT.root },
};

function feed() {
  const server = new FakeServer();
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: [PROJECT] };
      case "agent/list":
        return { agents: [AGENT] };
      case "session/list":
        return { items: [SESSION] };
      default:
        return {};
    }
  };
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
}

/** Opens the drawer from its button by keyboard; returns its panel. */
async function openDrawer(user: User): Promise<HTMLElement> {
  await within(screen.getByTestId("sidebar")).findByRole("link", { name: /Fix the retry test/ });
  screen.getByRole("button", { name: "Open sidebar" }).focus();
  await user.keyboard("{Enter}");
  const panel = within(screen.getByTestId("sidebar-drawer")).getByRole("complementary", {
    name: "Sidebar",
  });
  await within(panel).findByRole("link", { name: /Fix the retry test/ });
  return panel;
}

function drawerIsOpen(): boolean {
  const drawer = screen.getByTestId("sidebar-drawer");
  return within(drawer).queryByRole("link", { name: /Fix the retry test/ }) !== null;
}

describe("Escape in the drawer", () => {
  it("closes the theme menu first, back to its button, and the drawer only after", async () => {
    feed();
    const user = userEvent.setup();
    const panel = await openDrawer(user);
    const theme = within(panel).getByRole("button", { name: /^Theme:/ });
    theme.focus();
    await user.keyboard("{ArrowDown}");
    expect(within(panel).getByRole("menu")).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(within(panel).queryByRole("menu")).toBeNull();
    expect(drawerIsOpen()).toBe(true);
    expect(document.activeElement).toBe(theme);
    await user.keyboard("{Escape}");
    expect(drawerIsOpen()).toBe(false);
  });

  it("opens the drawer with its search focused from the title bar", async () => {
    feed();
    const user = userEvent.setup();
    const titleBar = within(screen.getByRole("banner"));
    const trigger = titleBar.getByRole("button", { name: "Search sessions" });
    await user.click(trigger);
    const panel = within(screen.getByTestId("sidebar-drawer"));
    const search = panel.getByRole("searchbox", { name: "Search sessions" });
    expect(document.activeElement).toBe(search);
    await user.keyboard("retry{Escape}{Escape}");
    expect(drawerIsOpen()).toBe(false);
    expect(document.activeElement).toBe(trigger);
  });

  it("clears the search first when it has text", async () => {
    feed();
    const user = userEvent.setup();
    const panel = await openDrawer(user);
    const search = within(panel).getByRole("searchbox", { name: "Search sessions" });
    search.focus();
    await user.keyboard("retry");
    await user.keyboard("{Escape}");
    expect((search as HTMLInputElement).value).toBe("");
    expect(drawerIsOpen()).toBe(true);
    expect(document.activeElement).toBe(search);
    await user.keyboard("{Escape}");
    expect(drawerIsOpen()).toBe(false);
  });
});

describe("Tab in the theme menu at the end of the drawer", () => {
  it("moves on round the drawer instead of landing on the menu's button", async () => {
    feed();
    const user = userEvent.setup();
    const panel = await openDrawer(user);
    const theme = within(panel).getByRole("button", { name: /^Theme:/ });
    theme.focus();
    await user.keyboard("{ArrowUp}");
    expect(within(panel).getByRole("menu").contains(document.activeElement)).toBe(true);
    await user.tab();
    expect(within(panel).queryByRole("menu")).toBeNull();
    expect(panel.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).not.toBe(theme);
  });
});

describe("a window that becomes wide", () => {
  it("closes the drawer, so Tab moves the focus again", async () => {
    feed();
    const user = userEvent.setup();
    await openDrawer(user);
    act(() => media.set(MEDIUM_SCREEN, true));
    expect(drawerIsOpen()).toBe(false);
    // No trap is left holding Tab: it moves the focus on, in the column sidebar too.
    const start = document.activeElement;
    let prevented = false;
    const spy = (e: KeyboardEvent) => {
      prevented = e.defaultPrevented;
    };
    document.addEventListener("keydown", spy);
    try {
      await user.tab();
    } finally {
      document.removeEventListener("keydown", spy);
    }
    expect(prevented).toBe(false);
    expect(document.activeElement).not.toBe(start);
  });
});
