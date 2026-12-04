// The frame from the keyboard alone (docs/keyboard.md, round 0): the focus goes to the main
// area after a route change (and stays on a session's tab when switching tabs), the phone
// drawer traps the focus and closes on Escape, removing a saved server asks first, and what
// only hovering showed in the sidebar and the usage strip shows on focus too.

import type { AgentInfo, Project, ProjectId, SessionId, SessionSummary } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatDateTime } from "../common/format";
import { CAPS, openSession, resetComposerState } from "../features/composer/test-session";
import { FakeServer } from "../test/fake-server";
import { renderApp, savedServer } from "../test/render";

beforeEach(resetComposerState);

afterEach(() => {
  vi.restoreAllMocks();
});

type User = ReturnType<typeof userEvent.setup>;

/** Presses Tab until `el` has the focus. */
async function tabTo(user: User, el: HTMLElement): Promise<void> {
  for (let i = 0; i < 80 && document.activeElement !== el; i++) await user.tab();
  expect(document.activeElement).toBe(el);
}

/** The tooltip that describes `el`, if one does. */
function tipOf(el: Element): HTMLElement | null {
  const ids = (el.getAttribute("aria-describedby") ?? "").split(" ");
  for (const id of ids) {
    const tip = document.getElementById(id);
    if (tip?.getAttribute("role") === "tooltip") return tip;
  }
  return null;
}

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

function summary(id: string, title: string, status: string): SessionSummary {
  return {
    id: id as SessionId,
    project_id: PROJECT.id,
    agent_id: "helper",
    archived: false,
    status,
    title,
    created_at: "2026-01-01T00:00:00.000Z",
    updated_at: "2026-01-01T00:05:00.000Z",
    workspace: { mode: "in_place", path: PROJECT.root },
  };
}

function feed(sessions: SessionSummary[]) {
  const server = new FakeServer();
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: [PROJECT] };
      case "agent/list":
        return { agents: [AGENT] };
      case "session/list":
        return { items: sessions };
      default:
        return {};
    }
  };
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
  return server;
}

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

describe("the focus after a route change", () => {
  it("goes to the main area when a sidebar link is followed", async () => {
    feed([summary("ses_1", "Fix the retry test", "idle")]);
    const user = userEvent.setup();
    const link = await sidebar().findByRole("link", { name: "Settings" });
    await tabTo(user, link);
    await user.keyboard("{Enter}");
    await screen.findByRole("heading", { name: "Settings" });
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("main")));
  });

  it("goes to the main area when a link in the waiting bar is followed and goes away", async () => {
    feed([summary("ses_1", "Fix the retry test", "waiting")]);
    const user = userEvent.setup();
    const bar = await screen.findByTestId("waiting-bar");
    const link = within(bar).getByRole("link", { name: "Fix the retry test" });
    await tabTo(user, link);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByTestId("waiting-bar")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("main")));
  });

  it("stays on a session's tab when switching tabs with the arrow keys", async () => {
    await openSession();
    const user = userEvent.setup();
    const conversation = screen.getByRole("tab", { name: "Conversation" });
    await tabTo(user, conversation);
    await user.keyboard("{ArrowRight}");
    await waitFor(() => expect(window.location.hash).not.toBe("#/s/ses_0001"));
    const selected = screen.getByRole("tab", { selected: true });
    expect(selected).not.toBe(conversation);
    expect(document.activeElement).toBe(selected);
  });
});

describe("the phone drawer", () => {
  it("takes the focus, keeps Tab inside, and closes on Escape back to its button", async () => {
    feed([summary("ses_1", "Fix the retry test", "idle")]);
    const user = userEvent.setup();
    await sidebar().findByRole("link", { name: /Fix the retry test/ });
    const button = screen.getByRole("button", { name: "Open sidebar" });
    await tabTo(user, button);
    await user.keyboard("{Enter}");
    const drawer = screen.getByTestId("sidebar-drawer");
    const panel = within(drawer).getByRole("complementary", { name: "Sidebar" });
    expect(document.activeElement).toBe(panel);
    await within(drawer).findByRole("link", { name: /Fix the retry test/ });
    for (let i = 0; i < 25; i++) {
      await user.tab();
      expect(panel.contains(document.activeElement)).toBe(true);
    }
    await user.tab({ shift: true });
    expect(panel.contains(document.activeElement)).toBe(true);
    await user.keyboard("{Escape}");
    expect(within(drawer).queryByRole("link", { name: /Fix the retry test/ })).toBeNull();
    expect(document.activeElement).toBe(button);
  });
});

describe("removing a saved server", () => {
  it("asks first, with Cancel focused, and acts only when confirmed", async () => {
    window.location.hash = "#/settings/servers";
    const server = feed([]);
    void server;
    const user = userEvent.setup();
    const remove = await screen.findByRole("button", { name: "Remove" });
    await tabTo(user, remove);
    await user.keyboard("{Enter}");
    const dialog = screen.getByRole("dialog", { name: "Remove this server?" });
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(remove);
    expect(screen.getAllByText("devbox").length).toBeGreaterThan(0);

    await user.keyboard("{Enter}");
    const again = screen.getByRole("dialog", { name: "Remove this server?" });
    await user.tab();
    expect(document.activeElement).toBe(within(again).getByRole("button", { name: "Remove" }));
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByText("No servers yet.")).toBeTruthy());
    // The button that opened the dialog went with the server: the focus is on the page.
    expect(document.activeElement).toBe(screen.getByRole("main"));
  });
});

describe("hints shown on focus", () => {
  it("gives a project's directory and a session's full date in the sidebar", async () => {
    feed([summary("ses_1", "Fix the retry test", "idle")]);
    const user = userEvent.setup();
    const project = await sidebar().findByRole("link", { name: "webapp" });
    await tabTo(user, project);
    expect(tipOf(project)?.hidden).toBe(false);
    expect(tipOf(project)?.textContent).toBe("/home/me/webapp");
    const session = sidebar().getByRole("link", { name: /Fix the retry test/ });
    await tabTo(user, session);
    expect(tipOf(project)?.hidden).toBe(true);
    expect(tipOf(session)?.hidden).toBe(false);
    expect(tipOf(session)?.textContent).toBe(
      `Updated ${formatDateTime("2026-01-01T00:05:00.000Z")}`,
    );
  });

  it("makes a usage number cut short a Tab stop that shows it in full", async () => {
    // Only the tokens value is wider than its column.
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.dataset.usage === "tokens" ? 200 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.dataset.usage === "tokens" ? 50 : 0;
    });
    await openSession();
    const user = userEvent.setup();
    const strip = screen.getByTestId("session-usage");
    const toggle = within(strip).getByRole("button", { name: "Usage" });
    await tabTo(user, toggle);
    expect(tipOf(toggle)?.textContent).toBe("Hide the usage numbers");
    expect(tipOf(toggle)?.hidden).toBe(false);
    const tokens = strip.querySelector('[data-usage="tokens"]')?.parentElement as HTMLElement;
    const cost = strip.querySelector('[data-usage="cost"]')?.parentElement as HTMLElement;
    await waitFor(() => expect(tokens.tabIndex).toBe(0));
    expect(cost.hasAttribute("tabindex")).toBe(false);
    await user.tab();
    expect(document.activeElement).toBe(tokens);
    const full = strip.querySelector<HTMLElement>("[data-usage-full]");
    expect(full?.hidden).toBe(false);
    expect(full?.textContent).toContain("Tokens in / out: ");
    await user.tab();
    expect(full?.hidden).toBe(true);
  });
});

describe("hints shown on keyboard focus only", () => {
  it("shows no sidebar hint for a click, and draws it over the page, not in the sidebar", async () => {
    feed([summary("ses_1", "Fix the retry test", "idle")]);
    const user = userEvent.setup();
    const project = await sidebar().findByRole("link", { name: "webapp" });
    const session = sidebar().getByRole("link", { name: /Fix the retry test/ });
    // A press focuses the link; its `title` covers hovering, so no second copy shows.
    await user.pointer({ keys: "[MouseLeft>]", target: session });
    expect(document.activeElement).toBe(session);
    expect(tipOf(session)?.hidden).toBe(true);
    await tabTo(user, project);
    const tip = tipOf(project) as HTMLElement;
    expect(tip.hidden).toBe(false);
    // Fixed to the window: the sidebar's scrolling box neither cuts it nor scrolls for it.
    expect(tip.className).toContain("fixed");
    expect(tip.className).not.toContain("absolute");
    expect(tip.className).toContain("pointer-events-none");
  });

  it("does not show a usage number in full for a click, and the line never takes the pointer", async () => {
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.dataset.usage === "tokens" ? 200 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.dataset.usage === "tokens" ? 50 : 0;
    });
    await openSession();
    const user = userEvent.setup();
    const strip = screen.getByTestId("session-usage");
    const tokens = strip.querySelector('[data-usage="tokens"]')?.parentElement as HTMLElement;
    await waitFor(() => expect(tokens.tabIndex).toBe(0));
    const full = strip.querySelector<HTMLElement>("[data-usage-full]") as HTMLElement;
    // It lies over the composer: clicks go through it.
    expect(full.className).toContain("pointer-events-none");
    await user.click(tokens);
    expect(document.activeElement).toBe(tokens);
    expect(full.hidden).toBe(true);
    await user.tab({ shift: true });
    await user.tab();
    expect(document.activeElement).toBe(tokens);
    expect(full.hidden).toBe(false);
  });
});
