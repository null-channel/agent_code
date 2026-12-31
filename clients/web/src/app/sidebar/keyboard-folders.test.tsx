// The project and session menus from the keyboard only, inside the phone's sidebar drawer:
// Tab to a project's menu, open it with the arrow keys, move the project; Escape closes the
// menu and not the drawer; Tab to a session's menu, rename it (Enter saves; Escape in the
// dialog closes the dialog only) and archive it. The focus never falls to the page body.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { project, summary, World } from "./test-world";

type User = ReturnType<typeof userEvent.setup>;

beforeEach(() => {
  // Every media query is false: a phone, where the sidebar is a drawer.
  vi.stubGlobal("matchMedia", (query: string) => ({
    media: query,
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
});

function drawer(): HTMLElement {
  return within(screen.getByTestId("sidebar-drawer")).getByRole("complementary", {
    name: "Sidebar",
  });
}

function drawerIsOpen(): boolean {
  return within(screen.getByTestId("sidebar-drawer")).queryByRole("navigation") !== null;
}

async function openDrawer(user: User): Promise<HTMLElement> {
  await within(screen.getByTestId("sidebar")).findByRole("link", { name: /Add dark mode/ });
  screen.getByRole("button", { name: "Open sidebar" }).focus();
  await user.keyboard("{Enter}");
  await within(drawer()).findByRole("link", { name: /Add dark mode/ });
  return drawer();
}

/** Presses Tab until the focus is on `name` (a button), at most 40 times. */
async function tabTo(user: User, name: string): Promise<HTMLElement> {
  for (let i = 0; i < 40; i++) {
    const el = document.activeElement as HTMLElement | null;
    if (el?.getAttribute("aria-label") === name) return el;
    await user.tab();
  }
  throw new Error(`Tab never reached ${name}`);
}

function order(panel: HTMLElement): string[] {
  return Array.from(panel.querySelectorAll<HTMLElement>("[data-project-section]")).map(
    (s) => s.getAttribute("aria-label") ?? "",
  );
}

describe("the sidebar menus from the keyboard, in the phone drawer", () => {
  it("moves a project, renames and archives a session", async () => {
    const user = userEvent.setup();
    const w = new World(
      [project("prj_a", "alpha"), project("prj_b", "beta")],
      [
        summary("ses_1", "prj_b", "Fix the retry test", {}, 1),
        summary("ses_2", "prj_b", "Add dark mode", {}, 2),
      ],
    ).render();
    const panel = await openDrawer(user);
    expect(order(panel)).toEqual(["alpha", "beta"]);

    // A project's menu: the down arrow opens it on its first item, the next arrow passes
    // "Move up" (disabled at the top), Enter moves the project, and the focus stays on its
    // button.
    const alphaMenu = await tabTo(user, "More actions for alpha");
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement?.textContent).toBe("Project settings");
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement?.textContent).toBe("Move down");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(order(drawer())).toEqual(["beta", "alpha"]));
    expect(w.calls("project/reorder")[0]?.project_ids).toEqual(["prj_b", "prj_a"]);
    expect(document.activeElement).toBe(alphaMenu);
    expect(drawerIsOpen()).toBe(true);

    // Escape closes the menu, not the drawer.
    await user.keyboard("{Enter}");
    expect(within(drawer()).getByRole("menu")).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(within(drawer()).queryByRole("menu")).toBeNull();
    expect(drawerIsOpen()).toBe(true);
    expect(document.activeElement).toBe(alphaMenu);

    // A session's menu: rename with Enter.
    // (Tab wraps round inside the drawer.)
    const sessionMenu = await tabTo(user, "More actions for Add dark mode");
    await user.keyboard("{Enter}");
    expect(document.activeElement?.textContent).toBe("Rename…");
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Rename session" });
    expect(document.activeElement).toBe(within(dialog).getByLabelText("Title"));
    await user.keyboard("{Control>}a{/Control}Dark theme{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(w.calls("session/update")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_2", title: "Dark theme" }),
    );
    expect(drawerIsOpen()).toBe(true);
    const renamedMenu = within(drawer()).getByRole("button", {
      name: "More actions for Dark theme",
    });
    expect(document.activeElement).toBe(renamedMenu);
    expect(sessionMenu).toBe(renamedMenu);

    // Escape in the rename dialog closes the dialog only.
    await user.keyboard("{Enter}{Enter}");
    await screen.findByRole("dialog", { name: "Rename session" });
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(drawerIsOpen()).toBe(true);
    expect(document.activeElement).toBe(renamedMenu);

    // Archive: the row goes, the focus goes to the next session, the drawer stays.
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(document.activeElement?.textContent).toBe("Move to project…");
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement?.textContent).toBe("Archive");
    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(within(drawer()).queryByRole("link", { name: /Dark theme/ })).toBeNull(),
    );
    expect(w.calls("session/update")[1]).toEqual(
      expect.objectContaining({ session_id: "ses_2", archived: true }),
    );
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(drawer()).getByRole("link", { name: /Fix the retry test/ }),
      ),
    );
    expect(drawerIsOpen()).toBe(true);

    // Archive the project from its menu: the focus goes to the next heading.
    await tabTo(user, "More actions for beta");
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement?.textContent).toBe("Archive project");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(order(drawer())).toEqual(["alpha"]));
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(drawer()).getByRole("button", { name: "Sessions in alpha" }),
      ),
    );
    expect(drawerIsOpen()).toBe(true);

    // Space folds the project, and unfolds it.
    await user.keyboard(" ");
    expect(document.activeElement?.getAttribute("aria-expanded")).toBe("false");
    await user.keyboard(" ");
    expect(document.activeElement?.getAttribute("aria-expanded")).toBe("true");
  });
});
