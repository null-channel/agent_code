import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { renderApp, savedServer } from "../../../test/render";
import { sessionButton, templates } from "../workflows/build";
import type { Workflows } from "../workflows/model";
import { recordedSession, sessionServer } from "./helpers";

function open(trusted = true) {
  const { project_id } = recordedSession();
  let workflows: Workflows = {
    archive_after_push: "manual",
    hooks: [
      sessionButton("test", project_id),
      sessionButton("local", "prj_other"),
      { ...sessionButton("local", project_id), disabled: true },
    ],
  };
  let running = false;
  const { server, session } = sessionServer({
    workflows: true,
    trusted,
    workspace: {
      mode: "worktree",
      path: "/test/my-branch",
      branch: "feature/session",
      base_ref: "main",
    },
    handle(req) {
      if (req.method === "workflow/activity") {
        return { sessions: running ? { [session.id]: { running: 1, queued: 0 } } : {} };
      }
      if (req.method === "workflow/run") {
        running = true;
        return {};
      }
      if (req.method === "workflow/set") workflows = req.params.workflows as Workflows;
      if (req.method === "workflow/get" || req.method === "workflow/set") {
        return {
          session_id: req.params.session_id,
          revision: "a",
          workflows,
          runs: workflows.hooks.map((_, i) => ({
            ticket: 3,
            status: running && i === 0 ? "Running · step 2 of 3" : null,
          })),
        };
      }
      return {};
    },
  });
  window.location.hash = `#/s/${session.id}/workflows`;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return { server, session, user: userEvent.setup() };
}

it("runs a reviewed command on the current session without pushing or prompting", async () => {
  const { server, session, user } = open();
  const run = await screen.findByRole("button", { name: "Run Install test copy" });
  expect(screen.getByRole("tab", { name: "Workflows" }).getAttribute("aria-selected")).toBe("true");
  expect(screen.getByText("feature/session")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Run Build & install" })).toBeNull();
  await user.click(run);
  const confirm = within(screen.getByRole("dialog"));
  expect(confirm.getByText(/Runs in \/test\/my-branch/)).toBeTruthy();
  expect(server.requests("workflow/run")).toHaveLength(0);
  await user.click(confirm.getByRole("button", { name: "Run workflow" }));
  await screen.findByText("Running · step 2 of 3");
  const view = within(screen.getByTestId("session-view"));
  await view.findByText("Workflow running");
  expect(run.hasAttribute("disabled")).toBe(true);
  await user.click(screen.getByRole("tab", { name: "Conversation" }));
  await user.click(view.getByRole("link", { name: "Workflow running" }));
  await view.findByText("Running · step 2 of 3");
  expect(view.queryByRole("link", { name: "Workflow running" })).toBeNull();
  expect(server.requests("workflow/run").map((r) => r.params)).toEqual([
    { session_id: session.id, revision: "a", ticket: 3, index: 0 },
  ]);
  expect(server.requests("turn/start")).toHaveLength(0);
  expect(server.requests("workspace/push")).toHaveLength(0);
});

it("adds an editable install preset only to this project and preserves existing rules", async () => {
  const { server, session, user } = open();
  await user.click(await screen.findByRole("button", { name: "Add workflow" }));
  await user.click(screen.getByRole("menuitem", { name: templates.local }));
  const editor = within(screen.getByRole("dialog"));
  expect(editor.getByLabelText("Project").hasAttribute("disabled")).toBe(true);
  await user.click(editor.getByText("Save workflow"));
  await waitFor(() => expect(server.requests("workflow/set")).toHaveLength(1));
  const saved = server.requests("workflow/set")[0]?.params.workflows as Workflows;
  expect(saved.archive_after_push).toBe("manual");
  expect(saved.hooks).toHaveLength(4);
  expect(saved.hooks[3]).toEqual(sessionButton("local", session.project_id));
  await screen.findByRole("button", { name: "Run Build & install" });
  expect(server.requests("workflow/run")).toHaveLength(0);
});

it("keeps workspace commands disabled until the user reviews trust", async () => {
  const { server } = open(false);
  const run = await screen.findByRole("button", { name: "Run Install test copy" });
  expect(run.hasAttribute("disabled")).toBe(true);
  expect(screen.getByRole("button", { name: "Review project trust" })).toBeTruthy();
  expect(server.requests("project/trust")).toHaveLength(0);
});

it("saves custom steps for this project's sessions without running them", async () => {
  const { server, session, user } = open();
  await user.click(await screen.findByRole("button", { name: "Add workflow" }));
  await user.click(screen.getByRole("menuitem", { name: templates.custom }));
  const editor = within(screen.getByRole("dialog"));
  await user.type(editor.getByLabelText("Workflow name"), "Build project");
  await user.type(editor.getByLabelText("Executable"), "/usr/bin/env");
  await user.click(editor.getByText("Add argument"));
  await user.type(editor.getByLabelText("Argument 1"), "make");
  await user.click(editor.getByText("Save workflow"));
  await screen.findByRole("button", { name: "Run Build project" });
  const saved = server.requests("workflow/set")[0]?.params.workflows as Workflows;
  expect(saved.hooks.at(-1)).toMatchObject({
    project_id: session.project_id,
    on: ["manual"],
    command: ["/usr/bin/env", "make"],
    workspace: true,
    archive: false,
  });
  expect(server.requests("workflow/run")).toHaveLength(0);
});
