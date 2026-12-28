// The sidebar follows the server feed: sessions appear, change status (with a marker when
// waiting for an answer) and disappear as server events arrive. Search filters; new
// sessions and projects go through the typed calls.

import type {
  AgentInfo,
  Capabilities,
  Project,
  ProjectId,
  SessionId,
  SessionSummary,
} from "@agentcode/protocol";
import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { FakeServer, INIT_RESULT, rpcError } from "../../test/fake-server";
import { renderApp, savedServer } from "../../test/render";

const CAPS: Capabilities = {
  commands: [],
  config: [],
  cost: "none",
  fork: false,
  images: false,
  mcp_passthrough: false,
  permission_modes: ["ask"],
  plan: false,
  questions: false,
  rate_limits: false,
  reasoning: "none",
  resume: false,
  rewind: "none",
  steer: false,
  subagents: false,
  system_prompt: "none",
  usage: "none",
};

const PROJECT: Project = {
  id: "prj_0001" as ProjectId,
  name: "webapp",
  root: "/home/me/webapp",
  git: true,
  created_at: "2026-01-01T00:00:00.000Z",
};

const AGENTS: AgentInfo[] = [
  {
    id: "helper",
    name: "Helper",
    driver: "x",
    availability: "available",
    capabilities: CAPS,
    config: [],
    models: [],
  },
  {
    id: "broken",
    name: "Broken",
    driver: "y",
    availability: "not_installed",
    capabilities: CAPS,
    config: [],
    models: [],
  },
];

function summary(id: string, title: string, status = "idle", minute = 0): SessionSummary {
  const ts = `2026-01-01T00:${String(minute).padStart(2, "0")}:00.000Z`;
  return {
    id: id as SessionId,
    project_id: PROJECT.id,
    agent_id: "helper",
    archived: false,
    status,
    title,
    created_at: ts,
    updated_at: ts,
    workspace: { mode: "in_place", path: PROJECT.root },
  };
}

function feedServer(sessions: SessionSummary[], worktrees = false): FakeServer {
  const server = new FakeServer();
  server.handshake = () => ({
    ...INIT_RESULT,
    capabilities: { workspace: { checkpoints: worktrees, worktrees } },
  });
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: [PROJECT] };
      case "agent/list":
        return { agents: AGENTS };
      case "session/list":
        return { items: sessions };
      default:
        return {};
    }
  };
  return server;
}

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

function event(type: string, data: unknown) {
  return { scope: "server", ts: "2026-01-01T00:10:00.000Z", type, data };
}

describe("sidebar", () => {
  it("shows projects and sessions and follows server events", async () => {
    const server = feedServer([summary("ses_1", "Fix the retry test", "idle", 1)]);
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });

    const nav = await sidebar().findByRole("navigation", { name: "Projects and sessions" });
    expect(within(nav).getByRole("region", { name: "webapp" })).toBeTruthy();
    const link = await within(nav).findByRole("link", { name: /Fix the retry test/ });
    expect(link.getAttribute("href")).toBe("#/s/ses_1");
    expect(link.dataset.status).toBe("idle");
    expect(within(nav).queryByTestId("waiting-marker")).toBeNull();

    // A session waiting for an answer gets a marker.
    server.event(
      event("session.changed", { session: summary("ses_1", "Fix the retry test", "waiting", 1) }),
    );
    await waitFor(() => expect(within(nav).getByTestId("waiting-marker")).toBeTruthy());
    // Visible from any view: the frame names it above the main area.
    expect(screen.getByTestId("waiting-bar").textContent).toContain("Fix the retry test");
    expect(within(nav).getByRole("link", { name: /Fix the retry test/ }).dataset.status).toBe(
      "waiting",
    );

    // A new session appears, newest first.
    server.event(
      event("session.created", { session: summary("ses_2", "Add dark mode", "running", 5) }),
    );
    const added = await within(nav).findByRole("link", { name: /Add dark mode/ });
    expect(added.dataset.status).toBe("running");
    const titles = within(nav)
      .getAllByRole("link")
      .map((a) => a.dataset.sessionId)
      .filter((id) => id !== undefined);
    expect(titles).toEqual(["ses_2", "ses_1"]);

    // Answered: the marker goes away. Deleted: the session goes away.
    server.event(
      event("session.changed", { session: summary("ses_1", "Fix the retry test", "running", 1) }),
    );
    await waitFor(() => expect(within(nav).queryByTestId("waiting-marker")).toBeNull());
    expect(screen.queryByTestId("waiting-bar")).toBeNull();
    server.event(
      event("session.deleted", { session: summary("ses_2", "Add dark mode", "idle", 5) }),
    );
    await waitFor(() =>
      expect(within(nav).queryByRole("link", { name: /Add dark mode/ })).toBeNull(),
    );

    // An unknown event type changes nothing and breaks nothing.
    server.event(event("something.new", { x: 1 }));
    server.event(
      event("project.changed", {
        project: { ...PROJECT, id: "prj_0002", name: "docs", root: "/home/me/docs" },
      }),
    );
    expect(await within(nav).findByRole("region", { name: "docs" })).toBeTruthy();
  });

  it("filters by search", async () => {
    const server = feedServer([
      summary("ses_1", "Fix the retry test", "idle", 1),
      summary("ses_2", "Add dark mode", "idle", 2),
    ]);
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
    const nav = await sidebar().findByRole("navigation", { name: "Projects and sessions" });
    await within(nav).findByRole("link", { name: /Add dark mode/ });
    const search = within(screen.getByRole("banner")).getByRole("searchbox", {
      name: "Search sessions",
    });
    await user.click(screen.getByRole("button", { name: "Hide project sidebar" }));
    expect(screen.queryByTestId("sidebar")).toBeNull();
    await user.type(search, "retry");
    expect(sidebar().queryByRole("link", { name: /Add dark mode/ })).toBeNull();
    expect(sidebar().getByRole("link", { name: /Fix the retry test/ })).toBeTruthy();
    await user.clear(search);
    await user.type(search, "nothing like it");
    expect(sidebar().getByText("Nothing matches.")).toBeTruthy();
    expect(sidebar().queryByRole("link", { name: /Fix the retry test/ })).toBeNull();
  });

  it("starts a session in a worktree when the server and project allow it", async () => {
    const server = feedServer([], true);
    server.handler = ((base) => (req, s) => {
      if (req.method === "session/create") {
        return {
          session: {
            ...summary("ses_9", "New"),
            capabilities: CAPS,
            config: {},
            usage: {},
            last_seq: 0,
          },
        };
      }
      return base(req, s);
    })(server.handler);
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });

    await sidebar().findByRole("region", { name: "webapp" });
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = await screen.findByRole("dialog", { name: "New session" });
    // Unavailable agents are listed but cannot be chosen.
    const broken = within(dialog).getByRole("radio", { name: /Broken.*not installed/ });
    expect((broken as HTMLInputElement).disabled).toBe(true);
    expect(within(dialog).getByLabelText("Work in a new git worktree")).toHaveProperty(
      "checked",
      true,
    );
    await user.type(within(dialog).getByLabelText(/Start from/), "HEAD");
    await user.type(within(dialog).getByLabelText("Branch"), "feature/x");
    await user.click(within(dialog).getByRole("button", { name: "Start session" }));

    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_9"));
    const call = server.requests("session/create")[0];
    expect(call?.params).toEqual(
      expect.objectContaining({
        project_id: "prj_0001",
        agent_id: "helper",
        workspace: { mode: "worktree", branch: "feature/x", base_ref: "HEAD" },
      }),
    );
  });

  it("starts a session with an agent not checked yet (the server was run with --no-probe)", async () => {
    const server = feedServer([]);
    const unchecked = AGENTS.map((a) =>
      a.id === "helper" ? { ...a, availability: "unknown" as const } : a,
    );
    server.handler = ((base) => (req, s) => {
      if (req.method === "agent/list") return { agents: unchecked };
      if (req.method === "session/create") {
        return {
          session: {
            ...summary("ses_8", "New"),
            capabilities: CAPS,
            config: {},
            usage: {},
            last_seq: 0,
          },
        };
      }
      return base(req, s);
    })(server.handler);
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });

    await sidebar().findByRole("region", { name: "webapp" });
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = await screen.findByRole("dialog", { name: "New session" });
    const helper = within(dialog).getByRole("radio", { name: /Helper.*not checked yet/ });
    expect((helper as HTMLInputElement).disabled).toBe(false);
    expect((helper as HTMLInputElement).checked).toBe(true);
    await user.click(within(dialog).getByRole("button", { name: "Start session" }));

    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_8"));
    expect(server.requests("session/create")[0]?.params).toEqual(
      expect.objectContaining({ project_id: "prj_0001", agent_id: "helper" }),
    );
  });

  it("says it is not connected, not loading, when the server refused the token", async () => {
    const server = feedServer([]);
    server.handshake = () => {
      throw rpcError(ERROR_CODES.unauthenticated, "unknown token");
    };
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_bad")] });
    await screen.findByText(/Disconnected from devbox/);
    expect(sidebar().getByText("Not connected.")).toBeTruthy();
    expect(sidebar().queryByText("Loading…")).toBeNull();
  });

  it("hides the worktree choice when the server has none", async () => {
    const server = feedServer([], false);
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
    await sidebar().findByRole("region", { name: "webapp" });
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = await screen.findByRole("dialog", { name: "New session" });
    expect(within(dialog).queryByLabelText("Work in a new git worktree")).toBeNull();
  });

  it("keeps both creation buttons in the Projects bar when the list is collapsed", async () => {
    const server = feedServer([]);
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
    await sidebar().findByRole("region", { name: "webapp" });
    const toggle = sidebar().getByRole("button", { name: "Projects" });
    const session = sidebar().getByRole("button", { name: "New session" });
    const project = sidebar().getByRole("button", { name: "Add project" });

    await user.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await user.click(project);
    await screen.findByRole("dialog", { name: "Add a project" });
    await user.keyboard("{Escape}");
    await user.click(session);
    await screen.findByRole("dialog", { name: "New session" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
  });

  it("adds a project by path", async () => {
    const server = feedServer([]);
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
    await sidebar().findByRole("region", { name: "webapp" });
    await user.click(sidebar().getByRole("button", { name: "Add project" }));
    const dialog = await screen.findByRole("dialog", { name: "Add a project" });
    await user.type(within(dialog).getByLabelText("Path"), "/home/me/docs");
    await user.click(within(dialog).getByRole("button", { name: "Add project" }));
    await waitFor(() => expect(server.requests("project/add")).toHaveLength(1));
    expect(server.requests("project/add")[0]?.params).toEqual(
      expect.objectContaining({ root: "/home/me/docs" }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});
