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
    expect(dialog.getByLabelText<HTMLInputElement>("Initialize Git repository").checked).toBe(true);
    // No `gh` on this computer: nothing offers a GitHub repository.
    expect(dialog.queryByLabelText("Create GitHub repository")).toBeNull();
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

  it("makes no GitHub repository unless the box is checked", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    const box = dialog.getByLabelText("Create GitHub repository") as HTMLInputElement;
    expect(box.checked).toBe(false);
    await user.click(dialog.getByRole("button", { name: "Options" }));
    // Visibility only applies to GitHub.
    expect(dialog.queryByLabelText("Visibility")).toBeNull();
    await user.type(field, "notes");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([{ name: "notes", repository: "local" }]),
    );
    expect(w.calls("project/create")[0]).not.toHaveProperty("visibility");
  });

  it("creates a plain folder with spaces without opening Options", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    await user.type(field, "AI Games");
    await user.click(dialog.getByLabelText("Initialize Git repository"));
    expect(dialog.queryByLabelText("Create GitHub repository")).toBeNull();
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([{ name: "AI Games", repository: "none" }]),
    );
  });

  it("clears GitHub validation and the GitHub choice when Git is turned off", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await user.type(field, "AI Games");
    await user.click(dialog.getByRole("button", { name: "Add project" }));
    expect(dialog.getByRole("alert").textContent).toContain("GitHub");
    expect(w.calls("project/create")).toEqual([]);
    await user.click(dialog.getByLabelText("Initialize Git repository"));
    expect(dialog.queryByRole("alert")).toBeNull();
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([{ name: "AI Games", repository: "none" }]),
    );
  });

  it("makes a private GitHub repository when the box is checked; public behind Options", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await user.click(dialog.getByRole("button", { name: "Options" }));
    const visibility = dialog.getByLabelText("Visibility") as HTMLSelectElement;
    expect(visibility.value).toBe("private");
    expect(Array.from(visibility.options).map((o) => o.textContent)).toEqual(["Private", "Public"]);
    await user.type(dialog.getByLabelText("Directory"), "~/work");
    // Computers are offered only when there are some.
    expect(dialog.queryByLabelText("Computer")).toBeNull();
    await user.type(field, "site");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([
        { name: "site", repository: "github", directory: "~/work" },
      ]),
    );
    expect(w.calls("project/create")[0]).not.toHaveProperty("visibility");
  });

  it("offers the personal account and organizations and creates under the chosen owner", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    expect(w.calls("project/github_owners")).toEqual([]);
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await dialog.findByRole("option", { name: "tools" });
    const owner = dialog.getByLabelText<HTMLSelectElement>("Repository owner");
    expect(Array.from(owner.options, (o) => o.textContent)).toEqual([
      "alice (personal)",
      "acme",
      "tools",
    ]);
    expect(owner.selectedIndex).toBe(0);
    await user.selectOptions(owner, "tools");
    await user.type(field, "site");
    expect(w.calls("project/github_owners")).toEqual([{}]);
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([
        { name: "site", repository: "github", github_owner: "tools" },
      ]),
    );
  });

  it("discards late results and clears the organization after changing computers", async () => {
    const { w, user, dialog, field } = await openDialog({
      capabilities: caps(true, true),
      machines: [machine("mch_a", "laptop", { capabilities: caps(true) })],
    });
    w.holding.add("project/github_owners");
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await user.type(field, "tool");
    expect(dialog.getByRole<HTMLButtonElement>("button", { name: "Create project" }).disabled).toBe(
      true,
    );
    await user.click(dialog.getByRole("button", { name: "Options" }));
    const computer = dialog.getByLabelText("Computer");
    w.holding.delete("project/github_owners");
    await user.selectOptions(computer, "mch_a");
    await dialog.findByRole("option", { name: "remote-org" });
    expect(w.calls("project/github_owners")).toEqual([{}, { machine_id: "mch_a" }]);
    const owner = dialog.getByLabelText<HTMLSelectElement>("Repository owner");
    await user.selectOptions(owner, "remote-org");
    w.release();
    await user.click(field);
    expect(owner.value).toBe("remote-org");
    await user.selectOptions(computer, "");
    await dialog.findByRole("option", { name: "alice (personal)" });
    expect(owner.selectedIndex).toBe(0);
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() => expect(w.calls("project/create")).toHaveLength(1));
    expect(w.calls("project/create")[0]).not.toHaveProperty("github_owner");
  });

  it("can retry a failed lookup and keeps the owner out of local projects", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    w.failing.set("project/github_owners", {
      code: ERROR_CODES.invalid_state,
      message: "Sign in to gh",
    });
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await dialog.findByText(/Sign in to gh/);
    w.failing.delete("project/github_owners");
    await user.click(dialog.getByRole("button", { name: "Retry" }));
    await dialog.findByRole("option", { name: "acme" });
    await user.selectOptions(dialog.getByLabelText("Repository owner"), "acme");
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    expect(dialog.queryByLabelText("Repository owner")).toBeNull();
    await user.type(field, "site");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() => expect(w.calls("project/create")).toHaveLength(1));
    expect(w.calls("project/create")[0]).not.toHaveProperty("github_owner");
  });

  it("still creates under the signed-in account on older servers", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    w.failing.set("project/github_owners", {
      code: ERROR_CODES.method_not_found,
      message: "Unknown method",
    });
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await dialog.findByText(/Update the server/);
    await user.type(field, "tool");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() => expect(w.calls("project/create")).toHaveLength(1));
    expect(w.calls("project/create")[0]).not.toHaveProperty("github_owner");
  });

  it("makes it public when Options says so", async () => {
    const { w, user, dialog, field } = await openDialog({ capabilities: caps(true) });
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await user.click(dialog.getByRole("button", { name: "Options" }));
    await user.selectOptions(dialog.getByLabelText("Visibility"), "public");
    await user.type(field, "site");
    await user.click(dialog.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([
        { name: "site", repository: "github", visibility: "public" },
      ]),
    );
  });

  it("remembers the box for the next new project", async () => {
    const first = await openDialog({ capabilities: caps(true) });
    await first.user.click(first.dialog.getByLabelText("Create GitHub repository"));
    await first.user.click(first.dialog.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const sidebar = within(screen.getByTestId("sidebar"));
    await first.user.click(await sidebar.findByRole("button", { name: "Add project" }));
    const again = within(await screen.findByRole("dialog", { name: "New project" }));
    const box = again.getByLabelText("Create GitHub repository") as HTMLInputElement;
    expect(box.checked).toBe(true);
    // Unchecking it is remembered as well.
    await first.user.click(box);
    await first.user.click(again.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await first.user.click(await sidebar.findByRole("button", { name: "Add project" }));
    const third = within(await screen.findByRole("dialog", { name: "New project" }));
    expect((third.getByLabelText("Create GitHub repository") as HTMLInputElement).checked).toBe(
      false,
    );
  });

  it("asks about a GitHub repository only for a new project, not a clone or a path", async () => {
    const { user, dialog, field } = await openDialog({ capabilities: caps(true) });
    await user.click(dialog.getByRole("button", { name: "Options" }));
    expect(dialog.getByLabelText("Create GitHub repository")).toBeTruthy();
    await user.type(field, "git@github.com:me/app.git");
    expect(field.dataset.kind).toBe("url");
    expect(dialog.queryByLabelText("Create GitHub repository")).toBeNull();
    expect(dialog.queryByLabelText("Initialize Git repository")).toBeNull();
    expect(dialog.getByLabelText("Directory")).toBeTruthy();
    await user.clear(field);
    await user.type(field, "~/work/app");
    expect(field.dataset.kind).toBe("path");
    expect(dialog.queryByLabelText("Create GitHub repository")).toBeNull();
    await user.clear(field);
    await user.type(field, "app");
    expect(dialog.getByLabelText("Create GitHub repository")).toBeTruthy();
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
    await user.type(field, "my/app");
    await user.click(dialog.getByRole("button", { name: "Add project" }));
    expect(dialog.getByRole("alert").textContent).toContain("cannot contain");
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
    expect(Array.from(computer.options).map((o) => o.textContent)).toEqual(["devbox", "laptop"]);
    expect(dialog.getByLabelText<HTMLInputElement>("Initialize Git repository").checked).toBe(true);
    // This computer has no gh; that one does, so the box is offered once it is chosen.
    expect(dialog.queryByLabelText("Create GitHub repository")).toBeNull();
    await user.selectOptions(computer, "mch_a");
    await user.click(dialog.getByLabelText("Create GitHub repository"));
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
  it("uses the selected organization when Enter creates the project inline", async () => {
    const w = new World([], [], { capabilities: caps(true) }).render();
    const user = userEvent.setup();
    await waitFor(() => expect(w.calls("agent/list").length).toBeGreaterThan(0));
    await user.click(
      await within(screen.getByTestId("sidebar")).findByRole("button", { name: "New session" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    await user.click(dialog.getByLabelText("Create GitHub repository"));
    await dialog.findByRole("option", { name: "acme" });
    await user.selectOptions(dialog.getByLabelText("Repository owner"), "acme");
    await user.type(dialog.getByLabelText("New project"), "site{Enter}");
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([
        { name: "site", repository: "github", github_owner: "acme" },
      ]),
    );
  });

  it("starts a session in a plain folder without requesting a worktree", async () => {
    const w = new World([], [], {
      capabilities: { ...caps(false), workspace: { checkpoints: true, worktrees: true } },
    }).render();
    const user = userEvent.setup();
    await waitFor(() => expect(w.calls("agent/list").length).toBeGreaterThan(0));
    await user.click(
      await within(screen.getByTestId("sidebar")).findByRole("button", { name: "New session" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    const field = dialog.getByLabelText("New project");
    await user.click(dialog.getByLabelText("Initialize Git repository"));
    await user.type(field, "AI Games{Enter}");
    await waitFor(() =>
      expect(w.calls("project/create")).toMatchObject([{ name: "AI Games", repository: "none" }]),
    );
    await waitFor(() => expect(dialog.queryByTestId("add-project-inline")).toBeNull());
    expect(dialog.queryByLabelText("Work in a new git worktree")).toBeNull();
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).not.toHaveProperty("workspace");
  });
});
