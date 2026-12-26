import type {
  InitializeResult,
  Project,
  SessionSummary,
  WorkspaceStatusResult,
} from "@agentcode/protocol";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FakeServer, INIT_RESULT } from "../../test/fake-server";
import { MobileConnection } from "../connection";
import { type FinishWorkflow, Review } from "./Review";

const at = "2026-12-26T00:00:00Z";
const project: Project = {
  id: "prj_0001",
  name: "Example",
  root: "/example",
  git: true,
  created_at: at,
};
const session: SessionSummary = {
  id: "ses_0001",
  project_id: project.id,
  agent_id: "agt_0001",
  title: "Implement review",
  status: "idle",
  archived: false,
  created_at: at,
  updated_at: at,
  workspace: { mode: "in_place", path: project.root },
};
const pending: WorkspaceStatusResult = {
  git: true,
  branch: "dev",
  remote: { key: "example.test/dev/code", url: "https://example.test/dev/code" },
  published: true,
  changed: 1,
  unpushed: 0,
  files: [{ path: "review.ts", change: "added" }],
};

const connections: MobileConnection[] = [];
afterEach(() => {
  for (const connection of connections.splice(0)) connection.disconnect();
});

async function review({
  scopes = INIT_RESULT.scopes,
  finish,
}: {
  scopes?: InitializeResult["scopes"];
  finish?: FinishWorkflow;
} = {}) {
  const server = new FakeServer();
  let status = pending;
  server.handshake = () => ({
    ...INIT_RESULT,
    scopes,
    capabilities: { workspace: { checkpoints: true, worktrees: true, push: true } },
  });
  server.handler = (request) => {
    switch (request.method) {
      case "project/list":
        return { projects: [project] };
      case "session/list":
        return { items: [session] };
      case "agent/list":
        return { agents: [] };
      case "workspace/status":
        return status;
      case "workspace/diff":
        return {
          files: [
            {
              path: "review.ts",
              change: "added",
              binary: false,
              added: 1,
              removed: 0,
              unified: "@@ -0,0 +1 @@\n+export const review = true;\n",
            },
          ],
        };
      case "workflow/run":
      case "workspace/push":
        return { branch: "dev", commit: "b0d", pushed: true };
      default:
        return {};
    }
  };
  const connection = new MobileConnection(server.connectorFor);
  connections.push(connection);
  connection.connect("example.test:7433", "act_test", "token");
  await waitFor(() =>
    expect(connection.getSnapshot().active?.server.getSnapshot().sync).toBe("synced"),
  );
  const active = connection.getSnapshot().active;
  if (!active) throw new Error("Expected a connected client");
  const done = vi.fn();
  render(
    <Review
      active={active}
      project={project}
      session={session}
      {...(finish && { finish })}
      onDone={done}
    />,
  );
  await screen.findByText("1 uncommitted file");
  return {
    server,
    done,
    updateStatus: (next: WorkspaceStatusResult) => {
      status = next;
    },
  };
}

it("shows the diff and commits and pushes only after explicit confirmation", async () => {
  const { server, done } = await review();
  expect(screen.getByText("origin/dev")).toBeTruthy();
  expect(screen.getByText(/shared checkout/)).toBeTruthy();
  const path = await screen.findByText("review.ts", { selector: "summary code" });
  act(() => {
    fireEvent.click(path);
  });
  await screen.findByText("+export const review = true;");

  fireEvent.change(screen.getByRole("textbox", { name: "Commit message" }), {
    target: { value: "feat: add phone review" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Review commit and push" }));
  expect(server.requests("workspace/push")).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Confirm commit and push" }));
  await screen.findByRole("heading", { name: "Committed and pushed" });
  expect(screen.getByText("b0d")).toBeTruthy();
  expect(done).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(done).toHaveBeenCalledTimes(1);
  expect(server.requests("workspace/push")[0]?.params).toMatchObject({
    session_id: session.id,
    message: "feat: add phone review",
  });
});

it("refreshes changed status and requires confirmation again", async () => {
  const { server, done, updateStatus } = await review();
  fireEvent.click(screen.getByRole("button", { name: "Review commit and push" }));
  updateStatus({ ...pending, files: [{ path: "other.ts", change: "modified" }] });
  fireEvent.click(screen.getByRole("button", { name: "Confirm commit and push" }));
  await screen.findByText("other.ts");
  expect(screen.getByRole("alert").textContent).toContain("Workspace status changed");
  expect(server.requests("workspace/push")).toHaveLength(0);
  expect(done).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Review commit and push" })).toBeTruthy();
});

it("allows read-only review without showing a push action", async () => {
  const { server } = await review({ scopes: ["read"] });
  expect(screen.getByText("This connection is read only for this action.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /push/i })).toBeNull();
  expect(server.requests("workspace/push")).toHaveLength(0);
});

it("sends workflow revision and ticket with the reviewed commit message", async () => {
  const { server, done } = await review({
    finish: { index: 2, revision: "rev", ticket: 7, title: "Finish Session" },
  });
  expect(screen.getByRole("heading", { name: "Finish Session" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Review commit and push" }));
  expect(server.requests("workflow/run")).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Confirm commit and push" }));
  await screen.findByRole("heading", { name: "Committed and pushed" });
  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(done).toHaveBeenCalledTimes(1);
  expect(server.requests("workflow/run")[0]?.params).toMatchObject({
    session_id: session.id,
    index: 2,
    revision: "rev",
    ticket: 7,
    commit_message: "feat: implement review",
  });
  expect(server.requests("workspace/push")).toHaveLength(0);
});
