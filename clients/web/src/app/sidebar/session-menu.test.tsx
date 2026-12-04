// A session row's menu: "Rename…" (the dialog: Enter saves, Escape cancels, an empty title
// is refused, a failure keeps what was typed) and "Archive" (the request, the focus after,
// and the project's page when the archived session was the open one). The row keeps the
// attributes other code finds sessions by.

import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, summary, World } from "./test-world";

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

function world(): World {
  return new World(
    [project("prj_1", "webapp")],
    [
      summary("ses_1", "prj_1", "Fix the retry test", { status: "waiting" }, 1),
      summary("ses_2", "prj_1", "Add dark mode", {}, 2),
    ],
  ).render();
}

async function openRename(user: ReturnType<typeof userEvent.setup>, title: string) {
  await user.click(await sidebar().findByRole("button", { name: `More actions for ${title}` }));
  await user.click(sidebar().getByRole("menuitem", { name: "Rename…" }));
  return screen.findByRole("dialog", { name: "Rename session" });
}

describe("a session row", () => {
  it("keeps the link's attributes beside its menu button", async () => {
    world();
    const link = await sidebar().findByRole("link", { name: /Fix the retry test/ });
    expect(link.getAttribute("href")).toBe("#/s/ses_1");
    expect(link.dataset.sessionId).toBe("ses_1");
    expect(link.dataset.status).toBe("waiting");
    expect(within(link).getByTestId("waiting-marker")).toBeTruthy();
    const button = sidebar().getByRole("button", { name: "More actions for Fix the retry test" });
    // Siblings: the button is not inside the link.
    expect(link.contains(button)).toBe(false);
    expect(link.closest("li")?.contains(button)).toBe(true);
  });
});

describe("renaming a session", () => {
  it("saves with Enter", async () => {
    const user = userEvent.setup();
    const w = world();
    const dialog = await openRename(user, "Add dark mode");
    const field = within(dialog).getByLabelText("Title") as HTMLInputElement;
    expect(field.value).toBe("Add dark mode");
    expect(document.activeElement).toBe(field);
    await user.clear(field);
    await user.type(field, "  Dark theme  {Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_2", title: "Dark theme" }),
    );
    expect(await sidebar().findByRole("link", { name: /Dark theme/ })).toBeTruthy();
    // The focus is back on the row's menu button.
    expect(document.activeElement).toBe(
      sidebar().getByRole("button", { name: "More actions for Dark theme" }),
    );
  });

  it("cancels with Escape", async () => {
    const user = userEvent.setup();
    const w = world();
    const dialog = await openRename(user, "Add dark mode");
    await user.type(within(dialog).getByLabelText("Title"), "x");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(w.calls("session/update")).toHaveLength(0);
    expect(document.activeElement).toBe(
      sidebar().getByRole("button", { name: "More actions for Add dark mode" }),
    );
  });

  it("refuses an empty title", async () => {
    const user = userEvent.setup();
    const w = world();
    const dialog = await openRename(user, "Add dark mode");
    const field = within(dialog).getByLabelText("Title");
    await user.clear(field);
    await user.type(field, "   {Enter}");
    expect(within(dialog).getByText("Enter a title.")).toBeTruthy();
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect(w.calls("session/update")).toHaveLength(0);
  });

  it("shows a failure in the dialog and keeps what was typed", async () => {
    const user = userEvent.setup();
    const w = world();
    w.failing.set("session/update", { code: ERROR_CODES.internal_error, message: "disk full" });
    const dialog = await openRename(user, "Add dark mode");
    const field = within(dialog).getByLabelText("Title") as HTMLInputElement;
    await user.clear(field);
    await user.type(field, "Dark theme{Enter}");
    expect((await within(dialog).findByRole("alert")).textContent).toContain("disk full");
    expect(field.value).toBe("Dark theme");
    const save = within(dialog).getByRole("button", { name: "Save" }) as HTMLButtonElement;
    expect(save.disabled).toBe(false);
    // Fixed on the server: a second try saves.
    w.failing.delete("session/update");
    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

describe("archiving a session", () => {
  it("sends session/update, removes the row and moves the focus to the next one", async () => {
    const user = userEvent.setup();
    const w = world();
    await user.click(
      await sidebar().findByRole("button", { name: "More actions for Add dark mode" }),
    );
    await user.click(sidebar().getByRole("menuitem", { name: "Archive" }));
    await waitFor(() => expect(w.calls("session/update")).toHaveLength(1));
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_2", archived: true }),
    );
    await waitFor(() =>
      expect(sidebar().queryByRole("link", { name: /Add dark mode/ })).toBeNull(),
    );
    await waitFor(() =>
      expect(document.activeElement).toBe(
        sidebar().getByRole("link", { name: /Fix the retry test/ }),
      ),
    );
    // Not the open session: the route stays.
    expect(window.location.hash).toBe("");
  });

  it("goes to the project's page when it was the open session", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/s/ses_2";
    const w = world();
    await screen.findByRole("heading", { level: 1, name: "Add dark mode" });
    await user.click(sidebar().getByRole("button", { name: "More actions for Add dark mode" }));
    await user.click(sidebar().getByRole("menuitem", { name: "Archive" }));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_1"));
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_2", archived: true }),
    );
  });

  it("says why next to the row when it fails, and the row stays", async () => {
    const user = userEvent.setup();
    const w = world();
    w.failing.set("session/update", { code: ERROR_CODES.forbidden, message: "not allowed" });
    await user.click(
      await sidebar().findByRole("button", { name: "More actions for Add dark mode" }),
    );
    await user.click(sidebar().getByRole("menuitem", { name: "Archive" }));
    const row = sidebar()
      .getByRole("link", { name: /Add dark mode/ })
      .closest("li") as HTMLElement;
    expect((await within(row).findByRole("alert")).textContent).toContain("not allowed");
    expect(document.activeElement).toBe(
      sidebar().getByRole("button", { name: "More actions for Add dark mode" }),
    );
  });
});
