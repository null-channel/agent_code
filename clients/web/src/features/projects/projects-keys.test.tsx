// Settings > Projects with the Vim keys (docs/keyboard.md 3.9): each control is a row, so `j`
// and `k` go from control to control; Enter and Space press it.

import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, World } from "../../app/sidebar/test-world";

const activeRow = () => (document.activeElement as HTMLElement).getAttribute("data-keys-row");

async function open(keysOff = false): Promise<World> {
  if (keysOff) window.localStorage.setItem("agentcode.web.keys.enabled", "off");
  window.location.hash = "#/settings/projects";
  const w = new World(
    [project("prj_1", "webapp"), project("prj_2", "attic", { archived: true })],
    [],
  ).render();
  await waitFor(() =>
    expect(document.querySelector('[data-main-area] [data-project-id="prj_1"]')).not.toBeNull(),
  );
  return w;
}

describe("Settings > Projects with the Vim keys", () => {
  it("j and k go from control to control; Space and Enter press it", async () => {
    const w = await open();
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    const rows: (string | null)[] = [];
    // The first `j` is in the list of pages (on this page's entry); `l` goes into the page.
    await user.keyboard("j");
    expect(activeRow()).toBe("projects");
    await user.keyboard("l");
    await waitFor(() => expect(activeRow()).toBe("prj_1:page"));
    rows.push(activeRow());
    for (let i = 0; i < 3; i++) {
      await user.keyboard("j");
      rows.push(activeRow());
    }
    expect(rows).toEqual(["prj_1:page", "prj_1:archive", "prj_2:page", "prj_2:archive"]);
    await user.keyboard(" ");
    await waitFor(() =>
      expect(w.calls("project/update")[0]).toEqual(
        expect.objectContaining({ project_id: "prj_2", archived: false }),
      ),
    );
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Archived projects" })).toBeNull(),
    );
    // In the server's order, by name: attic first now.
    await user.keyboard("gg");
    expect(activeRow()).toBe("prj_2:page");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_2/settings"));
  });

  it("leaves the page as it was with the keys off", async () => {
    await open(true);
    expect(screen.queryByTestId("bottom-line")).toBeNull();
    const user = userEvent.setup();
    await user.keyboard("j ");
    expect(document.querySelector("[data-keys-row][tabindex]")).toBeNull();
  });
});
