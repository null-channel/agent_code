import { AgentClient, ServerStore } from "@agentcode/client";
import type { AgentInfo, InitializeResult, Project } from "@agentcode/protocol";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FakeServer, INIT_RESULT, rpcError } from "../../test/fake-server";
import { loadTranscript } from "../../test/fixtures";
import { ScenarioServer } from "../../test/scenario-server";
import type { Active } from "../connection";
import { NewSession } from "./NewSession";

const fixture = new ScenarioServer(loadTranscript("plain_reply"));
const sample: Project = { ...fixture.project, name: "Examples", git: true };
const trusted: Project = {
  ...sample,
  id: "prj_trusted",
  name: "Trusted checkout",
  local_config: true,
  trusted: true,
};
const custom: AgentInfo = {
  ...fixture.agent,
  id: "helper",
  name: "Project helper",
  origin: "project",
  models: [{ id: "fast", name: "Fast", default: true, efforts: ["low", "high"] }],
};

const clients: AgentClient[] = [];
afterEach(() => {
  for (const client of clients.splice(0)) client.close();
});

function setup({
  projects = [sample],
  scopes = INIT_RESULT.scopes,
  online = true,
  worktrees = true,
  callTimeoutMs,
}: {
  projects?: Project[];
  scopes?: InitializeResult["scopes"];
  online?: boolean;
  worktrees?: boolean;
  callTimeoutMs?: number;
} = {}) {
  const server = new FakeServer();
  const info = {
    ...INIT_RESULT,
    scopes,
    capabilities: { workspace: { worktrees, checkpoints: true } },
  };
  server.handshake = () => info;
  server.handler = (req) => {
    if (req.method === "agent/list") {
      return {
        agents: req.params.project_id === trusted.id ? [fixture.agent, custom] : [fixture.agent],
      };
    }
    return { session: fixture.session };
  };
  const client = new AgentClient({
    connect: server.connector,
    client: { name: "mobile sessions test", kind: "web", version: "0.1.0" },
    ...(callTimeoutMs === undefined ? {} : { callTimeoutMs }),
  });
  const store = new ServerStore();
  store.load({ projects, agents: [fixture.agent], sessions: [] });
  const active: Active = { client, server: store, info, online };
  const view = store.getSnapshot();
  const onCreated = vi.fn();
  clients.push(client);
  client.start();
  const app = render(<NewSession active={active} view={view} onCreated={onCreated} />);
  return { ...app, active, view, server, onCreated };
}

function startButton() {
  return screen.getByRole<HTMLButtonElement>("button", { name: "Start session" });
}

it("creates a titled worktree session with an agent and model from the chosen project", async () => {
  const archived: Project = { ...sample, id: "prj_archived", name: "Past project", archived: true };
  const { server, onCreated } = setup({ projects: [sample, trusted, archived] });
  expect(screen.queryByRole("option", { name: /Past project/ })).toBeNull();
  fireEvent.change(screen.getByRole("combobox", { name: "Project" }), {
    target: { value: trusted.id },
  });
  await screen.findByRole("option", { name: "Project helper · This project" });
  fireEvent.change(screen.getByRole("combobox", { name: "Agent" }), {
    target: { value: custom.id },
  });
  fireEvent.click(screen.getByText("Model and reasoning options"));
  fireEvent.change(screen.getByRole("combobox", { name: "Effort" }), {
    target: { value: "high" },
  });
  fireEvent.change(screen.getByLabelText("Branch (optional)"), {
    target: { value: " api-tests " },
  });
  fireEvent.change(screen.getByLabelText("Title (optional)"), { target: { value: " API tests " } });
  fireEvent.click(startButton());

  await waitFor(() => expect(onCreated).toHaveBeenCalledExactlyOnceWith(fixture.session.id));
  expect(server.requests("agent/list").at(-1)?.params).toEqual({ project_id: trusted.id });
  expect(server.requests("session/create").map((entry) => entry.params)).toEqual([
    {
      project_id: trusted.id,
      agent_id: custom.id,
      title: "API tests",
      workspace: { mode: "worktree", branch: "api-tests" },
      config: { model: "fast", effort: "high" },
      idempotency_key: expect.any(String),
    },
  ]);
});

it("uses in-place creation where worktrees are unavailable and shows a server refusal", async () => {
  const { server, onCreated } = setup({
    projects: [{ ...sample, local_config: true }],
    worktrees: false,
  });
  const original = server.handler;
  server.handler = (request, current) => {
    if (request.method === "session/create") throw rpcError(-32000, "The agent could not start.");
    return original(request, current);
  };
  await waitFor(() => expect(startButton().disabled).toBe(false));
  expect(screen.getByText(/after you review and trust it/)).toBeTruthy();
  expect(screen.getByRole("combobox", { name: "Workspace" })).toHaveProperty("value", "in_place");
  expect(screen.queryByLabelText("Branch (optional)")).toBeNull();
  fireEvent.click(startButton());

  expect((await screen.findByRole("alert")).textContent).toBe("The agent could not start.");
  expect(server.requests("session/create")[0]?.params).toEqual({
    project_id: sample.id,
    agent_id: fixture.agent.id,
    idempotency_key: expect.any(String),
  });
  expect(onCreated).not.toHaveBeenCalled();
  expect(startButton().disabled).toBe(false);
});

it("blocks creation when disconnected or read only", async () => {
  const { active, view, server, onCreated, rerender } = setup({ online: false });
  expect(screen.getByRole("status").textContent).toMatch(/reconnect/);
  expect(startButton().disabled).toBe(true);
  rerender(
    <NewSession
      active={{ ...active, online: true, info: { ...active.info, scopes: ["read"] } }}
      view={view}
      onCreated={onCreated}
    />,
  );
  expect(screen.getByRole("status").textContent).toMatch(/read only/);
  expect(startButton().disabled).toBe(true);
  fireEvent.submit(screen.getByRole("form", { name: "Session setup" }));
  expect(server.requests("agent/list")).toHaveLength(0);
  expect(server.requests("session/create")).toHaveLength(0);
});

it("reuses the creation key when retrying an unconfirmed request", async () => {
  const { server, onCreated } = setup({ callTimeoutMs: 100 });
  const original = server.handler;
  server.handler = (request, current) => {
    if (request.method === "session/create" && current.requests("session/create").length === 1) {
      return undefined;
    }
    return original(request, current);
  };
  await waitFor(() => expect(startButton().disabled).toBe(false));
  fireEvent.click(startButton());
  expect((await screen.findByRole("alert")).textContent).toMatch(/Couldn’t confirm creation/);
  fireEvent.click(startButton());

  await waitFor(() => expect(onCreated).toHaveBeenCalledExactlyOnceWith(fixture.session.id));
  const [first, retry] = server.requests("session/create");
  expect(first?.params.idempotency_key).toEqual(expect.any(String));
  expect(retry?.params).toEqual(first?.params);
});
