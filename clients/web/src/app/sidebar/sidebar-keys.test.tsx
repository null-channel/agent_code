// The sidebar's Vim keys through the rendered app (docs/keyboard.md 3.6): its rows, `l` and
// Enter, `/`, `zo` `zc`, the cursor never left nowhere (a folded project, an archived
// session), and nothing of it with the keys off.

import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { SIDEBAR_SIDE_KEY } from "../layout";
import { project, summary, World } from "./test-world";

const active = () => document.activeElement as HTMLElement;
const activeRow = () => active().getAttribute("data-keys-row");

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

async function world(keys = true): Promise<World> {
  const w = new World(
    [project("prj_a", "alpha"), project("prj_b", "beta")],
    [
      summary("ses_1", "prj_a", "Fix the retry test", {}, 1),
      summary("ses_2", "prj_a", "Add dark mode", {}, 2),
      summary("ses_3", "prj_b", "Write the guide", {}, 3),
    ],
  ).render();
  await sidebar().findByRole("link", { name: /Write the guide/ });
  if (keys) await screen.findByTestId("bottom-line");
  return w;
}

/**
 * Puts the cursor in the sidebar: from the main area, the key towards its side, past the
 * main area's own panes when they lie that way.
 */
async function intoSidebar(user: ReturnType<typeof userEvent.setup>, key = "l") {
  screen.getByRole("main").focus();
  const inSidebar = () => screen.getByTestId("sidebar").contains(active());
  for (let i = 0; i < 3 && !inSidebar(); i++) await user.keyboard(key);
  expect(inSidebar()).toBe(true);
}

describe("the sidebar's rows", () => {
  it("are the headings, the sessions, then Add project and the sidebar bars", async () => {
    await world();
    const user = userEvent.setup();
    await intoSidebar(user);
    const seen = [activeRow()];
    for (let i = 0; i < 10; i++) {
      await user.keyboard("j");
      seen.push(activeRow());
    }
    expect(seen).toEqual([
      "project:prj_a",
      "session:ses_2",
      "session:ses_1",
      "project:prj_b",
      "session:ses_3",
      "add-project",
      "projects",
      "chats",
      "action:workflows",
      "action:usage",
      "settings",
    ]);
    await user.keyboard("gg");
    expect(activeRow()).toBe("project:prj_a");
  });

  it("l and Enter open the session, and on a project its page", async () => {
    await world();
    const user = userEvent.setup();
    await intoSidebar(user);
    await user.keyboard("jl");
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_2"));
    // The session has nothing in it yet: it opens with the caret in its prompt.
    await waitFor(() => expect(active().hasAttribute("data-keys-prompt")).toBe(true));
    // The prompt's own NORMAL mode first, then out of it.
    await user.keyboard("{Escape}{Escape}");
    await intoSidebar(user);
    await user.keyboard("gg{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_a"));
    await intoSidebar(user);
    await user.keyboard("G");
    expect(activeRow()).toBe("settings");
    await user.keyboard("l");
    await waitFor(() => expect(window.location.hash).toBe("#/settings"));
  });

  it("h moves to the main area; l on a row that opens nothing stays", async () => {
    await world();
    const user = userEvent.setup();
    await intoSidebar(user);
    await user.keyboard("G");
    await user.keyboard("5k");
    expect(activeRow()).toBe("add-project");
    // The sidebar is on the right: nothing lies beyond it.
    await user.keyboard("l");
    expect(activeRow()).toBe("add-project");
    await user.keyboard("h");
    expect(screen.getByTestId("sidebar").contains(active())).toBe(false);
    expect(screen.getByRole("main").contains(active())).toBe(true);
  });

  it("on the left: h from the main area is the sidebar, l on a row that opens nothing leaves it", async () => {
    window.localStorage.setItem(SIDEBAR_SIDE_KEY, "left");
    await world();
    const user = userEvent.setup();
    expect(screen.getByTestId("sidebar").dataset.side).toBe("left");
    await intoSidebar(user, "h");
    await user.keyboard("G");
    await user.keyboard("5k");
    expect(activeRow()).toBe("add-project");
    await user.keyboard("l");
    expect(screen.getByTestId("sidebar").contains(active())).toBe(false);
  });

  it("/ puts the caret in the search box, and Esc goes back to the rows", async () => {
    await world();
    const user = userEvent.setup();
    await intoSidebar(user);
    await user.keyboard("j/");
    const search = within(screen.getByRole("banner")).getByRole("searchbox", {
      name: "Search sessions",
    });
    expect(active()).toBe(search);
    await user.keyboard("guide");
    await waitFor(() =>
      expect(sidebar().queryByRole("link", { name: /Fix the retry test/ })).toBeNull(),
    );
    // The first Escape clears the search, the second leaves the field for the cursor.
    await user.keyboard("{Escape}{Escape}");
    expect(screen.getByTestId("sidebar").contains(active())).toBe(true);
    expect(active().hasAttribute("data-keys-row")).toBe(true);
  });

  it("zc folds the project from one of its sessions, the cursor on its heading; zo unfolds", async () => {
    await world();
    const user = userEvent.setup();
    await intoSidebar(user);
    await user.keyboard("jj");
    expect(activeRow()).toBe("session:ses_1");
    await user.keyboard("zc");
    await waitFor(() =>
      expect(sidebar().queryByRole("link", { name: /Add dark mode/ })).toBeNull(),
    );
    expect(activeRow()).toBe("project:prj_a");
    await user.keyboard("j");
    expect(activeRow()).toBe("project:prj_b");
    await user.keyboard("kzo");
    await sidebar().findByRole("link", { name: /Add dark mode/ });
    expect(activeRow()).toBe("project:prj_a");
    await user.keyboard("j");
    expect(activeRow()).toBe("session:ses_2");
  });

  it("keeps the cursor on a row when the session under it is archived elsewhere", async () => {
    const w = await world();
    const user = userEvent.setup();
    await intoSidebar(user);
    await user.keyboard("j");
    expect(activeRow()).toBe("session:ses_2");
    act(() => {
      const s = w.sessions[1];
      if (s !== undefined) w.emit("session.changed", { session: { ...s, archived: true } });
    });
    await waitFor(() =>
      expect(sidebar().queryByRole("link", { name: /Add dark mode/ })).toBeNull(),
    );
    await waitFor(() => expect(activeRow()).toBe("session:ses_1"));
  });
});

describe("with the Vim keys off", () => {
  it("marks no Tab stops and takes no key", async () => {
    window.localStorage.setItem("agentcode.web.keys.enabled", "off");
    await world(false);
    const user = userEvent.setup();
    const heading = screen
      .getByTestId("sidebar")
      .querySelector<HTMLElement>('[data-keys-row="project:prj_a"]');
    expect(heading?.hasAttribute("tabindex")).toBe(false);
    screen.getByRole("main").focus();
    await user.keyboard("hj/");
    expect(active()).toBe(screen.getByRole("main"));
    expect(screen.queryByTestId("bottom-line")).toBeNull();
  });
});
