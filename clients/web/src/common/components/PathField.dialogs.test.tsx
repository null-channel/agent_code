// The directory field inside the two dialogs that use it: Escape closes its list before the
// dialog, and both forms still add a project from a typed path.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import {
  browsed,
  browseServer,
  openAddDialog,
  openNewSession,
  shownNames,
} from "./PathFieldTestServer";

describe("in the add-project dialog", () => {
  it("closes the list on Escape, and the dialog on a second Escape", async () => {
    const server = browseServer();
    const user = userEvent.setup();
    const dialog = await openAddDialog(user, server);
    const field = within(dialog).getByRole("combobox", { name: "Path" });
    await waitFor(() => expect(shownNames()?.length).toBe(5));

    await user.keyboard("{Escape}");
    expect(shownNames()).toBeNull();
    expect(field.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByRole("dialog", { name: "Add a project" })).toBe(dialog);
    expect(document.activeElement).toBe(field);

    // Typing opens it again.
    await user.type(field, "~/c");
    await waitFor(() => expect(shownNames()).toEqual(["code/"]));
    await user.keyboard("{Escape}");
    expect(shownNames()).toBeNull();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("adds a project from a full path and the button, with suggestions showing", async () => {
    const server = browseServer();
    const user = userEvent.setup();
    const dialog = await openAddDialog(user, server);
    const field = within(dialog).getByRole("combobox", { name: "Path" });
    await user.type(field, "/home/me/code/alpha");
    await user.click(within(dialog).getByRole("button", { name: "Add project" }));
    await waitFor(() => expect(server.requests("project/add")).toHaveLength(1));
    expect(server.requests("project/add")[0]?.params).toEqual(
      expect.objectContaining({ root: "/home/me/code/alpha" }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("submits the text as shown, a taken suggestion's slash and ~ included", async () => {
    const server = browseServer();
    const user = userEvent.setup();
    const dialog = await openAddDialog(user, server);
    const field = within(dialog).getByRole("combobox", { name: "Path" });
    await user.type(field, "~/do");
    await waitFor(() => expect(shownNames()).toEqual(["docs/"]));
    await user.keyboard("{ArrowDown}{Enter}");
    expect((field as HTMLInputElement).value).toBe("~/docs/");
    await user.click(within(dialog).getByRole("button", { name: "Add project" }));
    await waitFor(() => expect(server.requests("project/add")).toHaveLength(1));
    expect(server.requests("project/add")[0]?.params).toEqual(
      expect.objectContaining({ root: "~/docs/" }),
    );
  });
});

describe("in the new-session dialog's inline form", () => {
  async function inline() {
    const server = browseServer();
    const user = userEvent.setup();
    const dialog = await openNewSession(user, server);
    const field = within(dialog).getByRole("combobox", { name: "Project directory" });
    await user.click(field);
    await waitFor(() => expect(shownNames()?.length).toBe(5));
    return { server, user, dialog, field: field as HTMLInputElement };
  }

  it("closes the list on Escape, and the dialog on a second Escape", async () => {
    const { user, dialog, field } = await inline();
    await user.keyboard("{Escape}");
    expect(shownNames()).toBeNull();
    expect(screen.getByRole("dialog", { name: "New session" })).toBe(dialog);
    expect(document.activeElement).toBe(field);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("takes a highlighted suggestion with Enter, and adds the project with Enter after", async () => {
    const { server, user, field } = await inline();
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{Enter}");
    expect(field.value).toBe("~/code/");
    expect(server.requests("project/add")).toHaveLength(0);
    await waitFor(() => expect(browsed(server)).toContain("~/code/"));
    await waitFor(() => expect(shownNames()).toEqual(["alpha/", "beta/"]));
    await user.type(field, "alpha{Enter}");
    await waitFor(() => expect(server.requests("project/add")).toHaveLength(1));
    expect(server.requests("project/add")[0]?.params).toEqual(
      expect.objectContaining({ root: "~/code/alpha" }),
    );
    expect(server.requests("session/create")).toHaveLength(0);
  });

  it("adds a project from a full path and the button, with suggestions showing", async () => {
    const { server, user, dialog, field } = await inline();
    await user.clear(field);
    await user.type(field, "/home/me/code/al");
    await waitFor(() => expect(browsed(server)).toContain("/home/me/code/al"));
    await user.click(within(dialog).getByRole("button", { name: "Add project" }));
    await waitFor(() => expect(server.requests("project/add")).toHaveLength(1));
    expect(server.requests("project/add")[0]?.params).toEqual(
      expect.objectContaining({ root: "/home/me/code/al" }),
    );
  });
});
