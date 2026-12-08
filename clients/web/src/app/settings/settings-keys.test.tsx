// Settings with the Vim keys (docs/keyboard.md 3.9): the keys act on the page when Settings
// opens; `h` goes to the list of pages, a pane of its own, where `l` opens the page under the
// cursor and moves into it; in a page `j` `k` go from control to control and Enter and Space
// act on the control.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, World } from "../sidebar/test-world";

const active = () => document.activeElement as HTMLElement;
const activeRow = () => active().getAttribute("data-keys-row");

async function render(hash: string) {
  window.location.hash = hash;
  new World([project("prj_a", "alpha")], []).render();
  await screen.findByRole("navigation", { name: "Settings" });
  await screen.findByTestId("bottom-line");
  screen.getByRole("main").focus();
  return userEvent.setup();
}

describe("the settings pages", () => {
  it("j k in the list, l into the page under the cursor, h back", async () => {
    const user = await render("#/settings/servers");
    // From the page, h is the list, on the shown page's entry.
    await user.keyboard("h");
    expect(activeRow()).toBe("servers");
    await user.keyboard("j");
    expect(activeRow()).toBe("appearance");
    await user.keyboard("l");
    await waitFor(() => expect(window.location.hash).toBe("#/settings/appearance"));
    await waitFor(() => expect(activeRow()).toBe("theme:system"));
    await user.keyboard("h");
    expect(activeRow()).toBe("appearance");
    // On the page shown, l moves into it.
    await user.keyboard("l");
    expect(activeRow()).toBe("theme:system");
  });

  it(":settings <page> from the list of pages puts the keys on that page", async () => {
    const user = await render("#/settings/servers");
    await user.keyboard("h");
    expect(activeRow()).toBe("servers");
    await user.keyboard(":");
    await user.keyboard("settings appearance{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/settings/appearance"));
    await user.keyboard("j");
    expect(activeRow()).toBe("theme:system");
  });

  it("moves from control to control; Space and Enter act on the control", async () => {
    const user = await render("#/settings/appearance");
    // The keys act on the page from the start, not on the list of pages beside it.
    await user.keyboard("j");
    expect(activeRow()).toBe("theme:system");
    await user.keyboard("j ");
    expect(activeRow()).toBe("theme:light");
    expect((screen.getByRole("radio", { name: "Light" }) as HTMLInputElement).checked).toBe(true);
    await user.keyboard("j{Enter}");
    expect((screen.getByRole("radio", { name: "Dark" }) as HTMLInputElement).checked).toBe(true);
    // The cursor stays on the row, never in a control.
    expect(activeRow()).toBe("theme:dark");
  });

  it("Appearance says which side the sidebar is on, and moves it", async () => {
    const user = await render("#/settings/appearance");
    expect(screen.getByTestId("sidebar").dataset.side).toBe("right");
    expect((screen.getByRole("radio", { name: "On the right" }) as HTMLInputElement).checked).toBe(
      true,
    );
    await user.keyboard("G");
    expect(activeRow()).toBe("sidebar:left");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByTestId("sidebar").dataset.side).toBe("left"));
    expect((screen.getByRole("radio", { name: "On the left" }) as HTMLInputElement).checked).toBe(
      true,
    );
    // The cursor stays on the row it acted on.
    expect(activeRow()).toBe("sidebar:left");
    await user.keyboard("k ");
    await waitFor(() => expect(screen.getByTestId("sidebar").dataset.side).toBe("right"));
  });

  it("Enter on the servers page's Remove asks, with Cancel focused", async () => {
    const user = await render("#/settings/servers");
    await user.keyboard("j");
    const rows = Array.from(
      screen.getByRole("region", { name: "Connection" }).querySelectorAll("[data-keys-row]"),
    ).map((r) => r.getAttribute("data-keys-row"));
    expect(rows.at(-1)).toBe("add-server");
    await user.keyboard("G");
    await user.keyboard("k");
    expect(activeRow()).toBe("remove:s_test");
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Remove this server?" });
    expect(active()).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.keyboard("q");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getAllByText("devbox").length).toBeGreaterThan(0);
  });
});
