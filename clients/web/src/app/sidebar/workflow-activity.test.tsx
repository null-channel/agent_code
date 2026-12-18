import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { project, summary, World } from "./test-world";

const capabilities = {
  workspace: { checkpoints: false, worktrees: false },
  workflows: true,
  workflow_activity: true,
};

it("shows background workflows per session and clears them independently of agent status", async () => {
  const user = userEvent.setup();
  window.location.hash = "#/s/first";
  const w = new World(
    [project("prj", "Project")],
    [summary("first", "prj", "First"), summary("second", "prj", "Second", { status: "waiting" })],
    { capabilities },
  );
  const handle = w.server.handler;
  let active = true;
  w.server.handler = (req, server) =>
    req.method === "workflow/activity"
      ? {
          sessions: active
            ? { first: { running: 2, queued: 1 }, second: { running: 0, queued: 1 } }
            : {},
        }
      : handle(req, server);
  w.render();

  const sidebar = within(await screen.findByTestId("sidebar"));
  const header = () => within(screen.getByTestId("session-view"));
  const running = "2 workflows running · 1 queued";
  await screen.findByTestId("session-view");
  await header().findByText(running);
  expect(sidebar.getByRole("link", { name: /First/ }).textContent).toContain(running);
  const second = sidebar.getByRole("link", { name: /Second/ });
  expect(second.textContent).toContain("Workflow queued");
  expect(second.textContent).toContain("Needs answer");
  expect(w.calls("session/subscribe").map((p) => p.session_id)).toEqual(["first"]);

  await user.click(second);
  await waitFor(() => expect(header().getByText("Workflow queued")).toBeTruthy());
  expect(header().queryByText(running)).toBeNull();
  expect(sidebar.getByText(running)).toBeTruthy();
  active = false;
  await waitFor(() => expect(screen.queryAllByText("Workflow queued")).toHaveLength(0));
  expect(screen.queryByText(running)).toBeNull();
  expect(sidebar.getByText("Needs answer")).toBeTruthy();
});

it("does not request activity without admin scope", async () => {
  const w = new World([project("prj", "Project")], [summary("one", "prj", "First")], {
    capabilities,
    scopes: ["read", "operate"],
  }).render();
  await screen.findByRole("link", { name: /First/ });
  expect(w.calls("workflow/activity")).toHaveLength(0);
});
