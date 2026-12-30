import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { renderApp, savedServer } from "../../../test/render";
import { resetPushState } from "../push/state";
import {
  deploymentHook,
  finishHook,
  finishLabel,
  type Hook,
  newHook,
  type Snapshot,
  type Workflows,
} from "../workflows/model";
import { sessionServer } from "./helpers";

afterEach(resetPushState);

function open(hooks: Hook[] = [], changes = false, rejectPush = false) {
  let changed = 2;
  let current: Snapshot = {
    revision: "first",
    supports_deployments: true,
    supports_commit_push_archive: true,
    workflows: { archive_after_push: "commit_and_push", hooks },
    runs: hooks.map(() => ({ ticket: 0, status: null })),
  };
  const { server, session } = sessionServer({
    push: true,
    workflows: true,
    trusted: true,
    handle(req) {
      switch (req.method) {
        case "workflow/activity":
          return { sessions: {} };
        case "workflow/get":
          return current;
        case "workflow/set": {
          const workflows = req.params.workflows as Workflows;
          current = {
            revision: "second",
            supports_commit_push_archive: true,
            workflows,
            runs: workflows.hooks.map(() => ({ ticket: 0, status: "Succeeded" })),
          };
          return current;
        }
        case "workflow/run":
          if (req.params.commit_message !== undefined) {
            changed = 0;
            if (rejectPush) throw { code: ERROR_CODES.conflict, message: "Remote rejected push" };
            return { branch: "main", commit: "a".repeat(40), pushed: true };
          }
          return {};
        case "workspace/status":
          return {
            git: true,
            changed,
            ahead: changed ? 0 : 1,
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

it("saves a manual finish preset without changing the ordinary push rule", async () => {
  const { server, session } = open();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: finishLabel }));
  const dialog = within(screen.getByRole("dialog"));
  expect((dialog.getByLabelText("Trigger") as HTMLSelectElement).disabled).toBe(true);
  expect(dialog.queryByText("Add command")).toBeNull();
  await user.selectOptions(dialog.getByLabelText("Project"), session.project_id);
  await user.click(dialog.getByText("Save workflow"));
  await screen.findByRole("heading", { name: finishLabel });
  expect(server.requests("workflow/set")[0]?.params).toMatchObject({
    workflows: {
      archive_after_push: "commit_and_push",
      hooks: [
        {
          on: ["manual"],
          when: {},
          command: [],
          project_id: session.project_id,
          commit_push_archive: true,
          archive: false,
        },
      ],
    },
  });
});

it("reviews files and sends the commit message with one confirmed finish request", async () => {
  const { server, session } = open([finishHook()], true);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: finishLabel }));
  const dialog = within(screen.getByRole("dialog", { name: finishLabel }));
  await dialog.findByText("2 files to commit");
  expect(dialog.getByText(/stays open until the new commit reaches main/)).toBeTruthy();
  expect(server.requests("workflow/run")).toHaveLength(0);
  const message = dialog.getByLabelText("Commit message");
  await user.clear(message);
  await user.type(message, "Done");
  await user.click(dialog.getByRole("button", { name: finishLabel }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(server.requests("workflow/run").map((r) => r.params)).toEqual([
    {
      revision: "first",
      index: 0,
      ticket: 0,
      session_id: session.id,
      commit_message: "Done",
    },
  ]);
  expect(server.requests("workspace/push")).toHaveLength(0);
  expect(server.requests("session/update")).toHaveLength(0);
});

it("shows activity while a finish workflow holds the connection, even after closing its dialog", async () => {
  const { server } = open([finishHook()], true);
  const handle = server.handler;
  server.handler = (req, source) =>
    req.method === "workflow/run" ? undefined : handle(req, source);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: finishLabel }));
  const dialog = within(screen.getByRole("dialog", { name: finishLabel }));
  await dialog.findByText("2 files to commit");
  await user.click(dialog.getByRole("button", { name: finishLabel }));
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  const view = within(screen.getByTestId("session-view"));
  expect(view.getByText("Workflow running")).toBeTruthy();
  server.send({
    jsonrpc: "2.0",
    id: server.requests("workflow/run")[0]?.id,
    result: { commit: "a".repeat(40), pushed: true },
  });
  await waitFor(() => expect(view.queryByText("Workflow running")).toBeNull());
});

it("keeps a rejected push visible and prevents a push-only retry from finishing", async () => {
  const { server } = open([finishHook()], true, true);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: finishLabel }));
  const dialog = within(screen.getByRole("dialog", { name: finishLabel }));
  await dialog.findByText("2 files to commit");
  await user.click(dialog.getByRole("button", { name: finishLabel }));
  expect((await dialog.findByRole("alert")).textContent).toContain("Remote rejected push");
  await dialog.findByText("Nothing to commit. The session stays open.");
  expect((dialog.getByTestId("push-confirm") as HTMLButtonElement).disabled).toBe(true);
  expect(server.requests("session/update")).toHaveLength(0);
  await user.click(dialog.getByRole("button", { name: "Cancel" }));
  expect((await screen.findByTestId("push-button")).textContent).toBe("Push");
});

it("saves a manual deployment with only project and inherited credential names", async () => {
  const { server, session } = open();
  const handler = server.handler;
  server.handler = (req, source) =>
    req.method === "secrets/get"
      ? {
          projects: { [session.project_id]: ["ssh:deploy", "proxy-only"] },
          membership: { [session.project_id]: "Shared" },
          organizations: { Shared: ["docr:publish"] },
        }
      : handler(req, source);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Deploy" }));
  const dialog = within(screen.getByRole("dialog"));
  await user.selectOptions(dialog.getByLabelText("Project"), session.project_id);
  await user.click(dialog.getByLabelText("Push to DigitalOcean Container Registry"));
  expect(dialog.queryByText("proxy-only")).toBeNull();
  await user.selectOptions(dialog.getByLabelText("Registry token"), "publish");
  const image = "registry.digitalocean.com/team/app:v1";
  await user.type(dialog.getByLabelText("Local Docker image with tag"), image);
  await user.click(dialog.getByLabelText("Run a remote script over SSH"));
  await user.selectOptions(dialog.getByLabelText("Deploy key"), "deploy");
  await user.type(dialog.getByLabelText("SSH user"), "deploy");
  await user.type(dialog.getByLabelText("Host in known_hosts"), "app.example.org");
  await user.type(dialog.getByLabelText("Remote script path"), "/bin/deploy");
  await user.click(dialog.getByText("Save workflow"));
  await screen.findByText("Succeeded");
  expect(server.requests("workflow/set")[0]?.params).toMatchObject({
    workflows: {
      hooks: [
        {
          on: ["manual"],
          command: [],
          project_id: session.project_id,
          deployment: {
            push: { secret: "publish", image },
            ssh: {
              secret: "deploy",
              user: "deploy",
              host: "app.example.org",
              port: 22,
              script: "/bin/deploy",
            },
          },
        },
      ],
    },
  });
  expect(server.requests("workflow/run")).toHaveLength(0);
});

it("shows deployment targets before sending a confirmed deployment", async () => {
  const { server } = open(
    [
      {
        ...deploymentHook(),
        deployment: {
          push: { secret: "publish", image: "registry.digitalocean.com/team/app:v1" },
          ssh: {
            secret: "deploy",
            user: "deploy",
            host: "app.example.org",
            port: 22,
            script: "/bin/deploy",
          },
        },
      },
    ],
    true,
  );
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Deploy" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText(/registry.digitalocean.com\/team\/app:v1/)).toBeTruthy();
  expect(dialog.getByText(/deploy@app.example.org:22/)).toBeTruthy();
  expect(server.requests("workflow/run")).toHaveLength(0);
  await user.click(dialog.getByRole("button", { name: "Run workflow" }));
  await waitFor(() =>
    expect(server.requests("workflow/run")[0]?.params).toMatchObject({ confirm_deployment: true }),
  );
  expect(server.requests("turn/start")).toHaveLength(0);
});
