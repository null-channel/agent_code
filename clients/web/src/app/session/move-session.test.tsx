import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { machine, project, summary, TS, World } from "../sidebar/test-world";

function setup() {
  const remote = machine("mch_other", "other");
  const source = project("prj_a", "agentcode");
  const target = project("prj_b", "nullflows");
  const session = summary("ses_1", source.id, "Explore", {
    workspace: { mode: "worktree", branch: "feature", base_ref: "main", path: "/worktrees/old" },
  });
  const w = new World(
    [
      source,
      target,
      project("prj_c", "hidden", { archived: true }),
      project("prj_d", "away", { machine_id: remote.id }),
    ],
    [session, summary("ses_2", source.id, "Working", { status: "running" })],
  );
  const answer = w.server.handler;
  w.server.handler = (req, server) => {
    if (req.method !== "session/move" || w.failing.has(req.method)) return answer(req, server);
    const next = {
      ...session,
      project_id: target.id,
      workspace: { ...session.workspace, path: "/worktrees/new" },
    };
    w.sessions[0] = next;
    queueMicrotask(() => {
      server.event({
        scope: "session",
        session_id: session.id,
        ts: TS,
        type: "sync.lost",
        data: {},
      });
      w.emit("session.changed", { session: next });
    });
    return { session: next };
  };
  return w.render();
}

it("moves an open session from the sidebar, keeping its route and refreshing its header", async () => {
  const user = userEvent.setup();
  window.location.hash = "#/s/ses_1";
  const w = setup();
  const sidebar = within(screen.getByTestId("sidebar"));
  await screen.findByRole("heading", { name: "Explore" });
  await user.click(sidebar.getByRole("button", { name: "Sessions in nullflows" }));
  await user.click(sidebar.getByRole("button", { name: "More actions for Explore" }));
  await user.click(sidebar.getByRole("menuitem", { name: "Move to project…" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Move session" }));
  const select = dialog.getByRole("combobox", { name: "Destination project" });
  expect(dialog.getAllByRole("option").map((o) => (o as HTMLOptionElement).value)).toEqual([
    "",
    "prj_b",
  ]);
  const submit = dialog.getByRole("button", { name: "Move" }) as HTMLButtonElement;
  expect(submit.disabled).toBe(true);
  await user.selectOptions(select, "prj_b");
  expect(dialog.getByText(/new worktree of nullflows/)).toBeTruthy();
  await user.click(submit);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(w.calls("session/move")).toEqual([
    { session_id: "ses_1", from_project_id: "prj_a", project_id: "prj_b" },
  ]);
  await waitFor(() => expect(w.calls("session/subscribe")).toHaveLength(2));
  expect(window.location.hash).toBe("#/s/ses_1");
  const link = await sidebar.findByRole("link", { name: /Explore/ });
  expect(link.closest("[data-project-section]")?.getAttribute("aria-label")).toBe("nullflows");
  const header = within(screen.getByRole("banner"));
  await user.click(header.getByRole("button", { name: "More actions for Explore" }));
  await user.click(header.getByRole("menuitem", { name: "Archive" }));
  await waitFor(() => expect(window.location.hash).toBe("#/p/prj_b"));
});

it("keeps the selection on failure and lets the user cancel from the header", async () => {
  const user = userEvent.setup();
  window.location.hash = "#/s/ses_1";
  const w = setup();
  w.failing.set("session/move", { code: ERROR_CODES.conflict, message: "Already busy" });
  await screen.findByRole("heading", { name: "Explore" });
  const header = within(screen.getByRole("banner"));
  await user.click(header.getByRole("button", { name: "More actions for Explore" }));
  await user.click(header.getByRole("menuitem", { name: "Move to project…" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Move session" }));
  const select = dialog.getByLabelText("Destination project") as HTMLSelectElement;
  await user.selectOptions(select, "prj_b");
  await user.click(dialog.getByRole("button", { name: "Move" }));
  expect((await dialog.findByRole("alert")).textContent).toContain("Already busy");
  expect(select.value).toBe("prj_b");
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(w.calls("session/move")).toHaveLength(1);
});

it("disables the move action while a turn runs", async () => {
  const user = userEvent.setup();
  setup();
  const sidebar = within(screen.getByTestId("sidebar"));
  await user.click(await sidebar.findByRole("button", { name: "More actions for Working" }));
  expect(sidebar.getByRole("menuitem", { name: "Move to project…" }).hasAttribute("disabled")).toBe(
    true,
  );
});
