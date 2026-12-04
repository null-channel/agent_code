// The new-session dialog never leaves a person stuck: with no project it adds one by its
// directory right there, and an agent that cannot be started says why.

import type { AgentInfo, Capabilities, Project, ProjectId, SessionId } from "@agentcode/protocol";
import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { FakeServer, rpcError } from "../../test/fake-server";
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

function project(n: number, name: string): Project {
  return {
    id: `prj_000${n}` as ProjectId,
    name,
    root: `/home/me/${name}`,
    git: false,
    created_at: "2026-01-01T00:00:00.000Z",
  };
}

function agent(id: string, availability: AgentInfo["availability"], message?: string): AgentInfo {
  return {
    id,
    name: id[0]?.toUpperCase() + id.slice(1),
    driver: "x",
    availability,
    capabilities: CAPS,
    config: [],
    models: [],
    ...(message !== undefined
      ? { probe: { installed: false, config: [], models: [], message } }
      : {}),
  };
}

const NOT_INSTALLED = "Claude is not installed: no `claude` program on PATH.";

/** A server with `projects`, whose `project/add` answers with `added` and sends no event. */
function serverWith(projects: Project[], agents: AgentInfo[], added?: Project): FakeServer {
  const server = new FakeServer();
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects };
      case "agent/list":
        return { agents };
      case "session/list":
        return { items: [] };
      case "project/add":
        if (added === undefined) throw rpcError(ERROR_CODES.invalid_params, "not a directory");
        return { project: added };
      case "session/create":
        return {
          session: {
            id: "ses_1" as SessionId,
            project_id: req.params.project_id,
            agent_id: req.params.agent_id,
            archived: false,
            status: "idle",
            title: "New",
            created_at: "2026-01-01T00:00:00.000Z",
            updated_at: "2026-01-01T00:00:00.000Z",
            workspace: { mode: "in_place", path: "/home/me/webapp" },
            capabilities: CAPS,
            config: {},
            usage: {},
            last_seq: 0,
          },
        };
      default:
        return {};
    }
  };
  return server;
}

async function openDialog(user: ReturnType<typeof userEvent.setup>, server: FakeServer) {
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
  const sidebar = within(screen.getByTestId("sidebar"));
  await waitFor(() => expect(server.requests("agent/list").length).toBeGreaterThan(0));
  await user.click(await sidebar.findByRole("button", { name: "New session" }));
  return within(await screen.findByRole("dialog", { name: "New session" }));
}

function start(dialog: ReturnType<typeof within>): HTMLButtonElement {
  return dialog.getByRole("button", { name: "Start session" }) as HTMLButtonElement;
}

describe("new session without a project", () => {
  it("adds the project by its directory right there, then starts the session in it", async () => {
    const webapp = project(1, "webapp");
    const server = serverWith([], [agent("helper", "available")], webapp);
    const user = userEvent.setup();
    const dialog = await openDialog(user, server);

    // Nothing to start in yet, and the dialog says what to do instead of sending the
    // person away.
    expect(dialog.queryByText("Add a project first.")).toBeNull();
    expect(dialog.queryByLabelText("Project")).toBeNull();
    await waitFor(() => expect(dialog.getByRole("radio", { name: /Helper/ })).toBeTruthy());
    expect(start(dialog).disabled).toBe(true);

    // Enter in the path adds the project; it does not submit the session form.
    await user.type(dialog.getByLabelText("Project directory"), "  /home/me/webapp{Enter}");
    await waitFor(() => expect(server.requests("project/add")).toHaveLength(1));
    expect(server.requests("project/add")[0]?.params).toEqual(
      expect.objectContaining({ root: "/home/me/webapp" }),
    );
    expect(server.requests("session/create")).toHaveLength(0);

    // The answer is enough: the project is chosen though the server sent no event for it.
    const select = (await dialog.findByLabelText("Project")) as HTMLSelectElement;
    expect(select.value).toBe("prj_0001");
    expect(dialog.queryByTestId("add-project-inline")).toBeNull();
    await waitFor(() => expect(start(dialog).disabled).toBe(false));

    // No title is asked for or sent: the server names the session from its first prompt.
    expect(dialog.queryByLabelText("Title")).toBeNull();
    await user.click(start(dialog));
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_1"));
    expect(server.requests("session/create")[0]?.params).toEqual(
      expect.objectContaining({ project_id: "prj_0001", agent_id: "helper" }),
    );
    expect(server.requests("session/create")[0]?.params).not.toHaveProperty("title");
  });

  it("shows the server's reason when the directory cannot be added, and lets it be corrected", async () => {
    const server = serverWith([], [agent("helper", "available")]);
    const user = userEvent.setup();
    const dialog = await openDialog(user, server);

    await user.click(dialog.getByRole("button", { name: "Add project" }));
    expect(dialog.getByRole("alert").textContent).toBe("Enter the project's directory.");
    expect(server.requests("project/add")).toHaveLength(0);

    await user.type(dialog.getByLabelText("Project directory"), "/nope");
    expect(dialog.queryByRole("alert")).toBeNull();
    await user.click(dialog.getByRole("button", { name: "Add project" }));
    expect((await dialog.findByRole("alert")).textContent).toContain("not a directory");
    // Still there to correct, and still nothing to start in.
    expect((dialog.getByLabelText("Project directory") as HTMLInputElement).value).toBe("/nope");
    expect(start(dialog).disabled).toBe(true);
    expect(
      (dialog.getByRole("button", { name: "Add project" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("adds another project from the dialog when some exist, or goes back to them", async () => {
    const docs = project(2, "docs");
    const server = serverWith([project(1, "webapp")], [agent("helper", "available")], docs);
    const user = userEvent.setup();
    const dialog = await openDialog(user, server);

    const select = (await dialog.findByLabelText("Project")) as HTMLSelectElement;
    expect(select.value).toBe("prj_0001");
    await user.click(dialog.getByRole("button", { name: "Add another project…" }));
    expect(dialog.queryByLabelText("Project")).toBeNull();
    // The first project is still chosen underneath but no longer shown: nothing starts in
    // it, by the button or by Enter in another field, while a directory is being typed.
    expect(start(dialog).disabled).toBe(true);
    await user.type(dialog.getByLabelText("New project's directory"), "/home/me/docs");
    await user.click(dialog.getAllByRole("radio")[0] as HTMLElement);
    await user.keyboard("{Enter}");
    expect(server.requests("session/create")).toHaveLength(0);
    await user.click(dialog.getByRole("button", { name: "Use an existing project" }));
    expect((dialog.getByLabelText("Project") as HTMLSelectElement).value).toBe("prj_0001");
    expect(start(dialog).disabled).toBe(false);

    await user.click(dialog.getByRole("button", { name: "Add another project…" }));
    await user.type(dialog.getByLabelText("New project's directory"), "/home/me/docs");
    await user.click(dialog.getByRole("button", { name: "Add project" }));
    await waitFor(() =>
      expect((dialog.getByLabelText("Project") as HTMLSelectElement).value).toBe("prj_0002"),
    );
    expect(
      within(dialog.getByLabelText("Project"))
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["webapp (/home/me/webapp)", "docs (/home/me/docs)"]);

    // The server's own event for it arrives later: it is listed once, and stays chosen.
    server.event({
      scope: "server",
      ts: "2026-01-01T00:10:00.000Z",
      type: "project.changed",
      data: { project: docs },
    });
    await waitFor(() => expect(server.requests("agent/list").length).toBeGreaterThan(1));
    expect(within(dialog.getByLabelText("Project")).getAllByRole("option")).toHaveLength(2);
    expect((dialog.getByLabelText("Project") as HTMLSelectElement).value).toBe("prj_0002");
  });

  it("says why an agent cannot be started, and that none can when that is so", async () => {
    const server = serverWith(
      [project(1, "webapp")],
      [
        agent("helper", "available"),
        agent("claude", "not_installed", NOT_INSTALLED),
        agent("odd id", "error", "It did not start."),
      ],
    );
    const user = userEvent.setup();
    const dialog = await openDialog(user, server);

    const claude = await dialog.findByRole("radio", { name: /Claude.*not installed/ });
    expect((claude as HTMLInputElement).disabled).toBe(true);
    // What the server's check said is under it, and read out with it.
    const why = dialog.getByText(NOT_INSTALLED, { exact: false });
    const whyId = why.closest("p")?.id ?? "";
    expect(claude.getAttribute("aria-describedby")).toBe(whyId);
    // One reference, whatever the agent's id holds (a space would make it two).
    const odd = dialog.getByRole("radio", { name: /Odd id.*failed its check/ });
    const oddWhy = dialog.getByText("It did not start.", { exact: false }).closest("p")?.id ?? "";
    expect(oddWhy).not.toMatch(/\s/);
    expect(odd.getAttribute("aria-describedby")).toBe(oddWhy);
    expect(oddWhy).not.toBe(whyId);
    // An agent that works has nothing to explain.
    expect(
      dialog.getByRole("radio", { name: /Helper/ }).getAttribute("aria-describedby"),
    ).toBeNull();
    expect(dialog.queryByTestId("no-usable-agent")).toBeNull();
    expect(start(dialog).disabled).toBe(false);
  });

  it("does not offer to start when no agent can be", async () => {
    const server = serverWith(
      [project(1, "webapp")],
      [agent("claude", "not_installed", NOT_INSTALLED)],
    );
    const user = userEvent.setup();
    const dialog = await openDialog(user, server);
    expect(await dialog.findByTestId("no-usable-agent")).toBeTruthy();
    expect(start(dialog).disabled).toBe(true);
  });
});
