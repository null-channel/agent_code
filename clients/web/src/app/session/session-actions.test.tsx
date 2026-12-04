// The open session's header: "Rename…" and "Archive" in its menu, and for an archived
// session an "Archived" marker with "Unarchive".

import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, summary, World } from "../sidebar/test-world";

function header() {
  return within(screen.getByTestId("session-view").querySelector("header") as HTMLElement);
}

async function open(archived = false): Promise<World> {
  window.location.hash = "#/s/ses_1";
  const w = new World(
    [project("prj_1", "webapp")],
    [summary("ses_1", "prj_1", "Fix the retry test", { archived })],
  ).render();
  await screen.findByRole("heading", { level: 1, name: "Fix the retry test" });
  return w;
}

describe("the session header", () => {
  it("renames the session", async () => {
    const user = userEvent.setup();
    const w = await open();
    await user.click(header().getByRole("button", { name: "More actions for Fix the retry test" }));
    await user.click(header().getByRole("menuitem", { name: "Rename…" }));
    const dialog = await screen.findByRole("dialog", { name: "Rename session" });
    const field = within(dialog).getByLabelText("Title");
    await user.clear(field);
    await user.type(field, "Retry fixed{Enter}");
    expect(await screen.findByRole("heading", { level: 1, name: "Retry fixed" })).toBeTruthy();
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_1", title: "Retry fixed" }),
    );
  });

  it("archives the session and goes to its project's page", async () => {
    const user = userEvent.setup();
    const w = await open();
    expect(header().queryByTestId("session-archived")).toBeNull();
    await user.click(header().getByRole("button", { name: "More actions for Fix the retry test" }));
    await user.click(header().getByRole("menuitem", { name: "Archive" }));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_1"));
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_1", archived: true }),
    );
  });

  it("marks an archived session and unarchives it", async () => {
    const user = userEvent.setup();
    const w = await open(true);
    expect(header().getByTestId("session-archived").textContent).toContain("Archived");
    // No "Archive" for a session that is archived.
    await user.click(header().getByRole("button", { name: "More actions for Fix the retry test" }));
    expect(header().queryByRole("menuitem", { name: "Archive" })).toBeNull();
    await user.keyboard("{Escape}");
    const unarchive = header().getByRole("button", { name: "Unarchive" });
    await user.click(unarchive);
    await waitFor(() => expect(header().queryByTestId("session-archived")).toBeNull());
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_1", archived: false }),
    );
    // The button went with the marker: the focus stays in the header.
    expect(document.activeElement).toBe(
      header().getByRole("button", { name: "More actions for Fix the retry test" }),
    );
    // Back in the sidebar.
    expect(
      await within(screen.getByTestId("sidebar")).findByRole("link", {
        name: /Fix the retry test/,
      }),
    ).toBeTruthy();
  });

  it("shows a failure next to the actions", async () => {
    const user = userEvent.setup();
    const w = await open(true);
    w.failing.set("session/update", { code: ERROR_CODES.internal_error, message: "disk full" });
    await user.click(header().getByRole("button", { name: "Unarchive" }));
    expect((await header().findByRole("alert")).textContent).toContain("disk full");
    expect(header().getByRole("button", { name: "Unarchive" }).getAttribute("aria-disabled")).toBe(
      null,
    );
  });
});
