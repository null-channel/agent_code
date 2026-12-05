// A picker's own keys with the Vim keys on (docs/keyboard.md 3.9): Ctrl-j Ctrl-k and Ctrl-n
// Ctrl-p move through the directory field's suggestions and a menu's items as the arrows do;
// with the Vim keys off (a menu outside the app) they do nothing.

import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { Menu } from "./Menu";
import { browseServer, openAddDialog, settle } from "./PathFieldTestServer";

function highlighted(field: HTMLElement): string | null {
  const id = field.getAttribute("aria-activedescendant");
  if (id === null) return null;
  return document.getElementById(id)?.querySelector(".font-mono")?.textContent ?? null;
}

describe("the directory field", () => {
  it("moves through its suggestions with Ctrl-j Ctrl-k and Ctrl-n Ctrl-p", async () => {
    const user = userEvent.setup();
    const server = browseServer();
    const dialog = await openAddDialog(user, server);
    const field = within(dialog).getByRole("combobox", { name: "Path" });
    await waitFor(() => expect(server.requests("project/browse")).toHaveLength(1));
    await settle();
    await waitFor(() => expect(screen.getAllByRole("option").length).toBeGreaterThan(1));
    await user.keyboard("{Control>}j{/Control}");
    expect(highlighted(field)).toBe("agentcode/");
    await user.keyboard("{Control>}n{/Control}");
    expect(highlighted(field)).toBe("agents/");
    await user.keyboard("{Control>}k{/Control}");
    expect(highlighted(field)).toBe("agentcode/");
    await user.keyboard("{Control>}j{/Control}{Control>}p{/Control}");
    expect(highlighted(field)).toBe("agentcode/");
  });
});

describe("a menu", () => {
  it("moves with Ctrl-j and Ctrl-k in the app", async () => {
    const user = userEvent.setup();
    const server = browseServer();
    await openAddDialog(user, server);
    await user.keyboard("{Escape}");
    const trigger = within(screen.getByTestId("sidebar")).getByRole("button", {
      name: "Choose a server",
    });
    trigger.focus();
    await user.keyboard("{ArrowDown}");
    const items = Array.from(
      within(screen.getByTestId("sidebar"))
        .getByRole("menu")
        .querySelectorAll('[role^="menuitem"]:not([disabled])'),
    );
    expect(document.activeElement).toBe(items[0]);
    await user.keyboard("{Control>}j{/Control}");
    expect(document.activeElement).toBe(items[1]);
    await user.keyboard("{Control>}k{/Control}");
    expect(document.activeElement).toBe(items[0]);
  });

  it("leaves Ctrl-j alone with the Vim keys off", async () => {
    const user = userEvent.setup();
    render(
      <Menu
        label="Actions"
        items={[
          { id: "a", label: "First", onSelect: () => {} },
          { id: "b", label: "Second", onSelect: () => {} },
        ]}
      />,
    );
    screen.getByRole("button", { name: "Actions" }).focus();
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "First" }));
    await user.keyboard("{Control>}j{/Control}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "First" }));
  });
});
