// Settings > Projects: "Archive" on each project, and the archived ones in a section of
// their own with "Unarchive".

import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, World } from "../../app/sidebar/test-world";
import { OLDER_SERVER } from "../../common/hooks/action";

function main() {
  return within(document.querySelector("[data-main-area]") as HTMLElement);
}

function row(id: string): HTMLElement {
  return document.querySelector(`[data-main-area] [data-project-id="${id}"]`) as HTMLElement;
}

async function open(): Promise<World> {
  window.location.hash = "#/settings/projects";
  const w = new World(
    [project("prj_1", "webapp"), project("prj_2", "attic", { archived: true })],
    [],
  ).render();
  await waitFor(() => expect(row("prj_1")).not.toBeNull());
  return w;
}

describe("Settings > Projects", () => {
  it("lists archived projects apart, with Unarchive", async () => {
    const user = userEvent.setup();
    const w = await open();
    const archived = main().getByRole("region", { name: "Archived projects" });
    expect(archived.contains(row("prj_2"))).toBe(true);
    expect(archived.contains(row("prj_1"))).toBe(false);
    await user.click(within(row("prj_2")).getByRole("button", { name: "Unarchive" }));
    await waitFor(() =>
      expect(main().queryByRole("region", { name: "Archived projects" })).toBeNull(),
    );
    expect(w.calls("project/update")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_2", archived: false }),
    );
    // The focus follows the project to its new place.
    expect(document.activeElement).toBe(
      within(row("prj_2")).getByRole("button", { name: "Archive" }),
    );
  });

  it("archives a project", async () => {
    const user = userEvent.setup();
    const w = await open();
    await user.click(within(row("prj_1")).getByRole("button", { name: "Archive" }));
    await waitFor(() =>
      expect(main().getByRole("region", { name: "Archived projects" }).contains(row("prj_1"))).toBe(
        true,
      ),
    );
    expect(w.calls("project/update")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_1", archived: true }),
    );
    expect(document.activeElement).toBe(
      within(row("prj_1")).getByRole("button", { name: "Unarchive" }),
    );
    expect(main().getByText("No projects.")).toBeTruthy();
  });

  it("shows failures next to the button, an older server's in words", async () => {
    const user = userEvent.setup();
    const w = await open();
    w.failing.set("project/update", { code: ERROR_CODES.method_not_found, message: "nope" });
    await user.click(within(row("prj_1")).getByRole("button", { name: "Archive" }));
    expect((await within(row("prj_1")).findByRole("alert")).textContent).toBe(OLDER_SERVER);
    w.failing.set("project/update", { code: ERROR_CODES.internal_error, message: "disk full" });
    await user.click(within(row("prj_1")).getByRole("button", { name: "Archive" }));
    await waitFor(() =>
      expect(within(row("prj_1")).getByRole("alert").textContent).toBe("disk full"),
    );
    expect(screen.getAllByRole("button", { name: "Archive" })).toHaveLength(1);
  });
});
