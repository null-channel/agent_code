// The one new-project field, where the server can create projects: a name creates, a
// repository clones, a path adds; the options behind "Options"; the computer; the work under
// way and closing the dialog meanwhile; a failure with what git printed. And the form inside
// the new-session dialog.

import type { ServerCapabilities } from "@agentcode/protocol";
import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { machine, project, World, type WorldOptions } from "./test-world";

function caps(github: boolean, machines = false): ServerCapabilities {
  return {
    workspace: { checkpoints: false, worktrees: false },
    projects: { create: true, github },
    ...(machines ? { machines: true } : {}),
  };
}

async function openDialog(options: WorldOptions, projects = [project("prj_a", "alpha")]) {
  const w = new World(projects, [], options).render();
  const user = userEvent.setup();
  const sidebar = within(screen.getByTestId("sidebar"));
  await waitFor(() => expect(w.calls("agent/list").length).toBeGreaterThan(0));
  await user.click(await sidebar.findByRole("button", { name: "Add project" }));
  const dialog = await screen.findByRole("dialog", { name: "New project" });
  return { w, user, dialog: within(dialog), field: within(dialog).getByRole("combobox") };
}

describe("the new-project field", () => {
  it("creates a project from a name, with local git where gh is missing", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(false) });
    expect(dialog.queryByLabelText("Repository")).toBeNull();
    await user.type(field, "my-app");
    expect(field.dataset.kind).toBe("name");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([{ name: "my-app", repository: "local" }]),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(w.calls("project/create")[0]).not.toHaveProperty("machine_id");
    expect(w.calls("project/create")[0]).not.toHaveProperty("directory");
  });

  it("makes a private GitHub repository by default where gh is there; public behind Options", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    await user.click(dialog.getByRole("button", { name: "Options" }));
    const repo = dialog.getByLabelText("Repository") as HTMLSelectElement;
    expect(repo.value).toBe("github-private");
    expect(Array.from(repo.options).map((o) => o.textContent)).toEqual([
      "GitHub, private",
      "GitHub, public",
      "Local git",
      "None",
    ]);
    await user.selectOptions(repo, "github-public");
    await user.type(dialog.getByLabelText("Directory"), "~/work");
    // Computers are offered only when there are some.
    expect(dialog.queryByLabelText("Computer")).toBeNull();
    await user.type(field, "site");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([
        { name: "site", repository: "github", visibility: "public", directory: "~/work" },
      ]),
    );
  });

  it("clones what git clone takes, says so while it works, and can be closed meanwhile", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    w.holding.add("project/create");
    await user.type(field, "git@github.com:me/app.git");
    expect(field.dataset.kind).toBe("url");
    await user.click(dialog.getByRole("button", { name: "Clone" }));
    expect(await dialog.findByRole("button", { name: "Cloning…" })).toBeTruthy();
    expect(w.calls("project/create")).toMatchObject([{ url: "git@github.com:me/app.git" }]);
    expect(w.calls("project/create")[0]).not.toHaveProperty("repository");
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    w.release();
    await within(screen.getByTestId("sidebar")).findByRole("region", { name: "app" });
  });

  it("adds an existing directory from a path", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    await user.type(field, "/srv/code/tool");
    expect(field.dataset.kind).toBe("path");
    await user.click(dialog.getByRole("button", { name: "Add project" }));
    await waitFor(() => expect(w.calls("project/add")).toMatchObject([{ root: "/srv/code/tool" }]));
    expect(w.calls("project/create")).toEqual([]);
  });

  it("refuses what is neither and shows the server's message with what git printed", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(false) });
    await user.type(field, "my app");
    await user.click(dialog.getByRole("button", { name: "Add project" }));
    expect(dialog.getByRole("alert").textContent).toContain("letters, digits");
    expect(w.calls("project/create")).toEqual([]);

    w.failing.set("project/create", {
      code: ERROR_CODES.invalid_state,
      message: "git clone failed",
      data: { detail: "fatal: repository not found" },
    });
    await user.clear(field);
    await user.type(field, "https://example.com/none.git");
    await user.click(dialog.getByRole("button", { name: "Clone" }));
    const alert = await dialog.findByRole("alert");
    await waitFor(() => expect(alert.textContent).toContain("git clone failed"));
    expect(alert.textContent).toContain("fatal: repository not found");
    expect(dialog.getByRole("button", { name: "Clone" })).toBeTruthy();
  });

  it("goes on the chosen computer, suggesting its directories", async () => {
    const { w, user, dialog, field } = await openDialog({
      capabilities: caps(false, true),
      machines: [
        machine("mch_a", "laptop", { capabilities: caps(true) }),
        machine("mch_b", "desk", { status: "disconnected" }),
      ],
    });
    await user.click(dialog.getByRole("button", { name: "Options" }));
    const computer = dialog.getByLabelText("Computer") as HTMLSelectElement;
    expect(Array.from(computer.options).map((o) => o.textContent)).toEqual([
      "This computer",
      "laptop",
    ]);
    expect((dialog.getByLabelText("Repository") as HTMLSelectElement).value).toBe("local");
    await user.selectOptions(computer, "mch_a");
    // That computer has gh: GitHub is offered there, and is the default.
    expect((dialog.getByLabelText("Repository") as HTMLSelectElement).value).toBe("github-private");
    await user.type(field, "~/");
    await waitFor(() =>
      expect(w.calls("project/browse").some((c) => c.machine_id === "mch_a")).toBe(true),
    );
    await user.clear(field);
    await user.type(field, "tool");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([
        { name: "tool", repository: "github", machine_id: "mch_a" },
      ]),
    );
  });

  it("does not suggest directories for a name", async () => {
    const { w, user, field } = await openDialog({ capabilities: caps(false) });
    await user.click(field);
    await user.type(field, "abc");
    await new Promise((r) => setTimeout(r, 200));
    expect(w.calls("project/browse")).toEqual([]);
  });
});

describe("the new-project form in the new-session dialog", () => {
  it("creates the project and offers it", async () => {
    const w = new World([], [], { capabilities: caps(false) }).render();
    const user = userEvent.setup();
    await waitFor(() => expect(w.calls("agent/list").length).toBeGreaterThan(0));
    await user.click(
      await within(screen.getByTestId("sidebar")).findByRole("button", { name: "New session" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    const field = dialog.getByLabelText("New project");
    await user.type(field, "fresh{Enter}");
    await waitFor(() => expect(w.calls("project/create")).toMatchObject([{ name: "fresh" }]));
    await waitFor(() => expect(dialog.queryByTestId("add-project-inline")).toBeNull());
  });
});
