// A project's page: archiving the project, or for an archived one saying so with
// "Unarchive"; and its archived sessions, listed from the server and kept right while the
// page is open.

import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { OLDER_SERVER } from "../../common/hooks/action";
import { project, summary, World } from "../sidebar/test-world";

function main() {
  return within(document.querySelector("[data-main-area]") as HTMLElement);
}

function archivedSection() {
  return within(main().getByRole("region", { name: "Archived sessions" }));
}

async function open(archived = false): Promise<World> {
  window.location.hash = "#/p/prj_1/settings";
  const w = new World(
    [project("prj_1", "webapp", archived ? { archived: true } : {})],
    [
      summary("ses_1", "prj_1", "Live one", {}, 1),
      summary("ses_2", "prj_1", "Old one", { archived: true }, 2),
      summary("ses_3", "prj_1", "Older one", { archived: true }, 3),
    ],
  ).render();
  await main().findByRole("heading", { level: 1, name: /webapp/ });
  return w;
}

describe("a project's page", () => {
  it("archives the project and then offers Unarchive", async () => {
    const user = userEvent.setup();
    const w = await open();
    const archive = main().getByRole("button", { name: "Archive project" });
    await user.click(archive);
    expect(await main().findByText(/This project is archived/)).toBeTruthy();
    expect(w.calls("project/update")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_1", archived: true }),
    );
    // The focus moved to the button that replaced the one pressed.
    expect(document.activeElement).toBe(main().getByRole("button", { name: "Unarchive" }));
    // Gone from the sidebar.
    await waitFor(() =>
      expect(
        within(screen.getByTestId("sidebar")).queryByRole("region", { name: "webapp" }),
      ).toBeNull(),
    );
    await user.click(main().getByRole("button", { name: "Unarchive" }));
    expect(await main().findByRole("button", { name: "Archive project" })).toBeTruthy();
    expect(w.calls("project/update")[1]).toEqual(
      expect.objectContaining({ project_id: "prj_1", archived: false }),
    );
  });

  it("says plainly that an archived project is archived", async () => {
    await open(true);
    expect(main().getByText(/This project is archived/)).toBeTruthy();
    expect(main().getByRole("button", { name: "Unarchive" })).toBeTruthy();
  });

  it("says when the server is too old to archive", async () => {
    const user = userEvent.setup();
    const w = await open();
    w.failing.set("project/update", { code: ERROR_CODES.method_not_found, message: "nope" });
    await user.click(main().getByRole("button", { name: "Archive project" }));
    const alert = await within(main().getByTestId("project-archive")).findByRole("alert");
    expect(alert.textContent).toBe(OLDER_SERVER);
    expect(main().getByRole("button", { name: "Archive project" })).toBeTruthy();
  });

  it("lists the archived sessions and unarchives them", async () => {
    const user = userEvent.setup();
    const w = await open();
    await waitFor(() =>
      expect(
        archivedSection()
          .getAllByRole("listitem")
          .map((li) => li.dataset.sessionId),
      ).toEqual(["ses_3", "ses_2"]),
    );
    expect(w.calls("session/list").some((p) => p.include_archived === true)).toBe(true);
    expect(w.calls("session/list").find((p) => p.include_archived === true)?.project_id).toBe(
      "prj_1",
    );

    const unarchive = archivedSection().getByRole("button", { name: "Unarchive Older one" });
    await user.click(unarchive);
    await waitFor(() =>
      expect(archivedSection().queryByRole("link", { name: "Older one" })).toBeNull(),
    );
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_3", archived: false }),
    );
    // The focus goes to the row that took its place.
    expect(document.activeElement).toBe(
      archivedSection().getByRole("button", { name: "Unarchive Old one" }),
    );
    // Back in the sidebar.
    expect(
      await within(screen.getByTestId("sidebar")).findByRole("link", { name: /Older one/ }),
    ).toBeTruthy();

    // Archived from elsewhere while the page is open: it joins the list.
    await user.click(
      within(screen.getByTestId("sidebar")).getByRole("button", {
        name: "More actions for Live one",
      }),
    );
    await user.click(
      within(screen.getByTestId("sidebar")).getByRole("menuitem", { name: "Archive" }),
    );
    expect(await archivedSection().findByRole("link", { name: "Live one" })).toBeTruthy();

    await user.click(archivedSection().getByRole("button", { name: "Unarchive Old one" }));
    await user.click(archivedSection().getByRole("button", { name: "Unarchive Live one" }));
    expect(await archivedSection().findByText("No archived sessions.")).toBeTruthy();
    expect(document.activeElement).toBe(archivedSection().getByRole("heading"));
  });

  it("says plainly when there are none", async () => {
    window.location.hash = "#/p/prj_1/settings";
    new World([project("prj_1", "webapp")], [summary("ses_1", "prj_1", "Live one")]).render();
    await main().findByRole("region", { name: "Archived sessions" });
    expect(await archivedSection().findByText("No archived sessions.")).toBeTruthy();
  });
});
