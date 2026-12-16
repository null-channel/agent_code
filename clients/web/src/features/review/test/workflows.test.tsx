import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { renderApp, savedServer } from "../../../test/render";
import { type Hook, newHook, type Snapshot, type Workflows } from "../workflows/model";
import { sessionServer } from "./helpers";

function open(hooks: Hook[] = [], changes = false) {
  let current: Snapshot = {
    revision: "first",
    workflows: { archive_after_push: "commit_and_push", hooks },
    runs: hooks.map(() => ({ ticket: 0, status: null })),
  };
  const { server, session } = sessionServer({
    push: true,
    workflows: true,
    handle(req) {
      switch (req.method) {
        case "workflow/get":
          return current;
        case "workflow/set": {
          const workflows = req.params.workflows as Workflows;
          current = {
            revision: "second",
            workflows,
            runs: workflows.hooks.map(() => ({ ticket: 0, status: "Succeeded" })),
          };
          return current;
        }
        case "workspace/status":
          return {
            git: true,
            changed: 2,
            remote: { key: "github.com/me/project", url: "git@github.com:me/project.git" },
          };
        case "workspace/diff":
          return { files: [] };
        default:
          return {};
      }
    },
  });
  window.location.hash = changes ? `#/s/${session.id}/changes` : "#/settings/workflows";
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return { server, session };
}

it("edits the built-in push rule without dropping existing filters or command arguments", async () => {
  const hook = {
    ...newHook(),
    command: ["/bin/echo", "hello world"],
    when: { "/data/pushed": true },
    on: ["workspace.pushed"],
  };
  const { server } = open([hook]);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Edit push rule" }));
  await user.selectOptions(screen.getByLabelText("Archive session after"), "manual");
  await user.click(screen.getByRole("button", { name: "Save rule" }));
  await screen.findByText("Any manual push");
  expect(server.requests("workflow/set")[0]?.params).toEqual({
    revision: "first",
    workflows: { archive_after_push: "manual", hooks: [hook] },
  });
});

it("builds a successful-turn test workflow, requires a project and shows the saved steps", async () => {
  const { server, session } = open();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Run tests after a turn" }));
  const dialog = within(screen.getByRole("dialog"));
  await user.click(dialog.getByText("Save workflow"));
  expect(dialog.getByRole("alert").textContent).toContain("Choose a project");
  expect(server.requests("workflow/set")).toHaveLength(0);
  await user.selectOptions(dialog.getByLabelText("Project"), session.project_id);
  await user.click(dialog.getByText("cargo test --workspace"));
  await user.click(dialog.getByText("Add command"));
  await user.type(dialog.getAllByLabelText("Executable")[1] as HTMLElement, "/bin/true");
  await user.click(dialog.getByLabelText("Archive session"));
  await user.click(dialog.getByText("Save workflow"));
  await screen.findByText("Succeeded");
  expect(server.requests("workflow/set")[0]?.params).toMatchObject({
    revision: "first",
    workflows: {
      hooks: [
        {
          on: ["turn.completed"],
          when: { "/data/turn/status": "completed" },
          command: ["/usr/bin/env", "cargo", "test", "--workspace"],
          next_commands: [["/bin/true"]],
          archive: true,
          project_id: session.project_id,
          workspace: true,
        },
      ],
    },
  });
  await user.click(screen.getByLabelText("Enable Run project tests"));
  await screen.findByText("Disabled");
  await user.click(screen.getByRole("button", { name: "Delete Run project tests" }));
  await user.click(screen.getByRole("button", { name: "Delete workflow" }));
  await screen.findByText("Connect an event to an action");
  expect(server.requests("workflow/set")[2]?.params).toMatchObject({
    revision: "second",
    workflows: { hooks: [] },
  });
});

it("offers a manual workflow in Changes and keeps the ordinary push in the menu", async () => {
  const { server, session } = open(
    [
      {
        ...newHook(),
        name: "Check and archive",
        on: ["manual"],
        when: {},
        command: ["/bin/true"],
        archive: true,
      },
    ],
    true,
  );
  const user = userEvent.setup();
  const button = await screen.findByRole("button", { name: "Check and archive" });
  await user.click(await screen.findByRole("button", { name: "More actions" }));
  await screen.findByRole("menuitem", { name: "Commit 2 files and push" });
  await user.keyboard("{Escape}");
  await user.click(button);
  expect(server.requests("workflow/run")).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Run workflow" }));
  await waitFor(() =>
    expect(server.requests("workflow/run")[0]?.params).toEqual({
      revision: "first",
      index: 0,
      ticket: 0,
      session_id: session.id,
    }),
  );
  expect(server.requests("workspace/push")).toHaveLength(0);
});

it("can promote a different session button without losing the other actions", async () => {
  const first = { ...newHook(), name: "Test", on: ["manual"], when: {}, command: ["/bin/true"] };
  const second = { ...first, name: "Finish", archive: true, command: [] };
  const { server } = open([first, second]);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Make primary" }));
  await waitFor(() =>
    expect(server.requests("workflow/set")[0]?.params).toMatchObject({
      revision: "first",
      workflows: { hooks: [second, first] },
    }),
  );
});
