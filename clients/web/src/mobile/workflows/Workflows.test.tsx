import { AgentClient, ServerStore } from "@agentcode/client";
import type { Project, SessionSummary } from "@agentcode/protocol";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { finishHook, newHook } from "../../features/review/workflows/model";
import { FakeServer, INIT_RESULT } from "../../test/fake-server";
import type { Active } from "../connection";
import { Workflows } from "./Workflows";

const session: SessionSummary = {
  id: "ses_mobile",
  project_id: "prj_mobile",
  status: "idle",
  agent_id: "agent_test",
  archived: false,
  created_at: "2026-12-26T00:00:00Z",
  updated_at: "2026-12-26T00:00:00Z",
  workspace: { mode: "worktree", path: "/repo/mobile", branch: "mobile", base_ref: "main" },
};

const project: Project = {
  id: session.project_id,
  root: "/repo",
  name: "Project",
  git: true,
  trusted: true,
  created_at: session.created_at,
};

const sync = {
  ...newHook(),
  name: "Sync checkout",
  on: ["manual"],
  command: ["just", "sync"],
  workspace: true,
  project_id: project.id,
};

const clients: AgentClient[] = [];
afterEach(() => {
  for (const client of clients.splice(0)) client.close();
});

function open() {
  const server = new FakeServer();
  const client = new AgentClient({
    connect: server.connector,
    client: { name: "mobile workflows test", kind: "other", version: "0.1.0" },
  });
  clients.push(client);
  const info = {
    ...INIT_RESULT,
    capabilities: {
      workspace: { ...INIT_RESULT.capabilities.workspace, push: true },
      workflows: true,
    },
  };
  server.handshake = () => info;
  const active: Active = { client, server: new ServerStore(), info, online: true };
  const onFinish = vi.fn();
  let readsAfterRun = 0;
  server.handler = (request) => {
    if (request.method !== "workflow/get") return {};
    const ran = server.requests("workflow/run").length > 0;
    const status =
      ran && readsAfterRun++ === 0 ? "Running · step 1 of 1" : ran ? "Succeeded" : null;
    return {
      session_id: request.params.session_id,
      revision: "rev",
      workflows: {
        archive_after_push: "manual",
        hooks: [
          sync,
          { ...sync, name: "Disabled sync", disabled: true },
          { ...sync, name: "Other project sync", project_id: "prj_other" },
          { ...sync, name: "Automatic sync", on: ["turn.completed"] },
          finishHook(),
        ],
      },
      runs: [
        { ticket: ran ? 8 : 7, status },
        { ticket: 0 },
        { ticket: 0 },
        { ticket: 0 },
        { ticket: 2 },
      ],
    };
  };
  const props = { active, session, project, onFinish };
  client.start();
  return { server, props, ...render(<Workflows {...props} />) };
}

it("confirms a configured workflow and follows its progress to completion", async () => {
  const { server } = open();
  const run = await screen.findByRole<HTMLButtonElement>("button", { name: "Run Sync checkout" });
  expect(screen.queryByText("Disabled sync")).toBeNull();
  expect(screen.queryByText("Other project sync")).toBeNull();
  expect(screen.queryByText("Automatic sync")).toBeNull();
  fireEvent.click(run);
  const confirm = within(screen.getByRole("region", { name: "Confirm Sync checkout" }));
  expect(confirm.getByText("just sync")).toBeTruthy();
  expect(confirm.getByText("Runs in /repo/mobile.")).toBeTruthy();
  expect(server.requests("workflow/run")).toHaveLength(0);
  fireEvent.click(confirm.getByRole("button", { name: "Run workflow" }));

  await screen.findByText("Running · step 1 of 1");
  expect(
    screen.getByRole<HTMLButtonElement>("button", { name: "Run Sync checkout" }).disabled,
  ).toBe(true);
  await screen.findByText("Succeeded", {}, { timeout: 4000 });
  expect(
    screen.getByRole<HTMLButtonElement>("button", { name: "Run Sync checkout" }).disabled,
  ).toBe(false);
  expect(server.requests("workflow/run").map(({ params }) => params)).toEqual([
    { session_id: session.id, revision: "rev", index: 0, ticket: 7 },
  ]);
});

it("hands off a commit workflow to the Git review form without running it", async () => {
  const { props, server } = open();
  const label = "Commit, push and archive";
  fireEvent.click(await screen.findByRole("button", { name: `Review ${label}` }));
  expect(props.onFinish).toHaveBeenCalledWith({
    index: 4,
    revision: "rev",
    ticket: 2,
    title: label,
  });
  expect(server.requests("workflow/run")).toHaveLength(0);
});

it("blocks workspace workflows on untrusted, busy or offline chats", async () => {
  const { props, rerender, server } = open();
  const button = await screen.findByRole<HTMLButtonElement>("button", {
    name: "Run Sync checkout",
  });
  rerender(<Workflows {...props} project={{ ...project, trusted: false }} />);
  expect(button.disabled).toBe(true);
  rerender(<Workflows {...props} session={{ ...session, status: "waiting" }} />);
  expect(button.disabled).toBe(true);
  rerender(<Workflows {...props} active={{ ...props.active, online: false }} />);
  expect(screen.queryByRole("button", { name: "Run Sync checkout" })).toBeNull();
  expect(server.requests("workflow/run")).toHaveLength(0);
});

it("explains workflow pairing scopes without loading commands", async () => {
  const { props, rerender, server } = open();
  const info: Active["info"] = { ...props.active.info, scopes: ["read", "operate"] };
  rerender(<Workflows {...props} active={{ ...props.active, info }} />);
  expect(screen.getByText(/select Read, Operate and Admin/)).toBeTruthy();
  await waitFor(() => expect(props.active.client.status.getSnapshot().state).toBe("connected"));
  expect(server.requests("workflow/get")).toHaveLength(0);
});
