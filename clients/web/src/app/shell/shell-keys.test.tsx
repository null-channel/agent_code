// The shell's keys and commands through the rendered app (docs/keyboard.md 3.1, 3.9, 3.10):
// the session switcher, `]s` `[s` and `<C-^>`, `gn` and `:new`, `:connect`, `:project`,
// `:trust` and `:untrust`, `h` opening the drawer on a narrow window, and none of it with
// the keys off.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderApp, savedServer } from "../../test/render";
import { SIDEBAR_SIDE_KEY } from "../layout";
import { AGENT, project, summary, World } from "../sidebar/test-world";

type User = ReturnType<typeof userEvent.setup>;

const active = () => document.activeElement as HTMLElement;

function world(): World {
  const w = new World(
    [
      project("prj_a", "alpha"),
      project("prj_b", "beta", { local_config: true }),
      project("prj_c", "gamma", { local_config: true, trusted: true }),
    ],
    [
      summary("ses_1", "prj_a", "Fix the retry test", {}, 1),
      summary("ses_2", "prj_a", "Add dark mode", {}, 2),
      summary("ses_3", "prj_b", "Write the guide", {}, 3),
    ],
  );
  w.agents = [AGENT, { ...AGENT, id: "other", name: "Other agent" }];
  return w;
}

async function ready(): Promise<User> {
  await within(screen.getByTestId("sidebar")).findByRole("link", { name: /Write the guide/ });
  await screen.findByTestId("bottom-line");
  screen.getByRole("main").focus();
  return userEvent.setup();
}

/**
 * The session at `hash` has opened. It has nothing in it yet, so it opens with the caret in
 * its prompt; Esc leaves the prompt for NORMAL mode (the first Esc is the prompt's own NORMAL).
 */
async function opened(user: User, hash: string): Promise<void> {
  await waitFor(() => expect(window.location.hash).toBe(hash));
  await waitFor(() => expect(active().hasAttribute("data-keys-prompt")).toBe(true));
  await user.keyboard("{Escape}{Escape}");
}

/** Types a `:` command and runs it. */
async function command(user: User, line: string): Promise<void> {
  await user.keyboard(":");
  await user.keyboard(`${line}{Enter}`);
}

const message = () => screen.queryByTestId("key-message")?.textContent ?? null;

describe("the session switcher", () => {
  it("starts with the latest five across projects and searches older sessions too", async () => {
    const w = world();
    for (let i = 4; i <= 6; i++) {
      w.sessions.push(summary(`ses_${i}`, "prj_b", `Task ${i}`, {}, i));
    }
    w.render();
    const user = await ready();
    await user.keyboard("gs");
    const dialog = within(await screen.findByRole("dialog", { name: "Sessions" }));
    expect(dialog.getAllByRole("option")).toHaveLength(5);
    expect(dialog.queryByRole("option", { name: /retry/ })).toBeNull();
    await user.keyboard("retry");
    expect(dialog.getByRole("option").textContent).toContain("Fix the retry test");
  });

  it("gs filters as you type, moves with Ctrl-j and Enter opens", async () => {
    world().render();
    const user = await ready();
    await user.keyboard("gs");
    const dialog = await screen.findByRole("dialog", { name: "Sessions" });
    const field = within(dialog).getByRole("combobox", { name: "Find a session" });
    expect(active()).toBe(field);
    const options = () =>
      within(dialog)
        .getAllByRole("option")
        .map((o) => o.textContent ?? "");
    // The latest updated first.
    expect(options()[0]).toContain("Write the guide");
    expect(options()).toHaveLength(3);
    await user.keyboard("alpha");
    expect(options()).toHaveLength(2);
    expect(options()[0]).toContain("Add dark mode");
    await user.keyboard("{Control>}j{/Control}");
    expect(within(dialog).getByRole("option", { selected: true }).textContent).toContain(
      "Fix the retry test",
    );
    await user.keyboard("{Control>}k{/Control}{ArrowDown}{Control>}n{/Control}");
    // Round from the last to the first.
    expect(within(dialog).getByRole("option", { selected: true }).textContent).toContain(
      "Add dark mode",
    );
    await user.keyboard("{Control>}p{/Control}{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_1"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it(":sessions opens it filtered; Esc closes it and the cursor is somewhere", async () => {
    world().render();
    const user = await ready();
    await command(user, "sessions guide");
    const dialog = await screen.findByRole("dialog", { name: "Sessions" });
    expect(within(dialog).getAllByRole("option")).toHaveLength(1);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(active()).not.toBe(document.body);
  });
});

describe("moving between sessions", () => {
  it("]s and [s follow the sidebar's order, with a count; Ctrl-^ goes back", async () => {
    world().render();
    const user = await ready();
    // The sidebar: alpha (Add dark mode, Fix the retry test), beta (Write the guide).
    await user.keyboard("]s");
    await opened(user, "#/s/ses_2");
    await user.keyboard("]s");
    await opened(user, "#/s/ses_1");
    await user.keyboard("[[s");
    await opened(user, "#/s/ses_2");
    await user.keyboard("5]s");
    await opened(user, "#/s/ses_3");
    await user.keyboard("{Control>}^{/Control}");
    await screen.findByRole("heading", { name: "Add dark mode" });
    await user.keyboard("{Control>}6{/Control}");
    await screen.findByRole("heading", { name: "Write the guide" });
  });

  it("Ctrl-^ with no page before says so", async () => {
    world().render();
    const user = await ready();
    await user.keyboard("{Control>}^{/Control}");
    expect(message()).toBe("No previous page");
  });
});

describe("sessions needing attention", () => {
  it("cycles across projects by priority and age, continuing past results as they become read", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const w = world();
    w.sessions.push(
      summary("ses_new", "prj_a", "New error", { status: "error" }, 8),
      summary("ses_old", "prj_b", "Old error", { status: "error" }, 7),
      summary("ses_ask", "prj_a", "Question", { status: "waiting" }, 5),
      summary("ses_first", "prj_b", "First result", { status: "running" }, 2),
      summary("ses_second", "prj_a", "Second result", { status: "running" }, 3),
    );
    w.render();
    const user = await ready();
    w.sessions = w.sessions.map((s) => {
      if (s.status !== "running") return s;
      const session = { ...s, status: s.id === "ses_first" ? "idle" : "closed" };
      w.emit("session.changed", { session });
      return session;
    });
    const sidebar = within(screen.getByTestId("sidebar"));
    await waitFor(() => expect(sidebar.getAllByTitle("Finished, unread")).toHaveLength(2));
    for (const id of ["ses_old", "ses_new", "ses_ask", "ses_first", "ses_second", "ses_old"]) {
      await user.keyboard("]a");
      await opened(user, `#/s/${id}`);
    }
    expect(sidebar.queryByTitle("Finished, unread")).toBeNull();
    await user.keyboard("[[a");
    await opened(user, "#/s/ses_ask");
    await user.keyboard("2]a");
    await opened(user, "#/s/ses_new");
  });

  it("starts backward at the last request and follows the live list after it is answered", async () => {
    const w = world();
    const ask = summary("ses_ask", "prj_a", "Question", { status: "waiting" }, 5);
    w.sessions.push(
      ask,
      summary("ses_earlier", "prj_b", "Permission", { status: "waiting" }, 4),
      summary("ses_error", "prj_a", "Error", { status: "error" }, 7),
    );
    w.render();
    const user = await ready();
    await user.keyboard("[[a");
    await opened(user, "#/s/ses_ask");
    w.emit("session.changed", { session: { ...ask, status: "running" } });
    await within(screen.getByTestId("sidebar")).findByTitle("Running");
    await user.keyboard("[[a");
    await opened(user, "#/s/ses_earlier");
    await user.keyboard("]a");
    await opened(user, "#/s/ses_error");
  });

  it("skips archived projects and sessions, running sessions and old idle sessions", async () => {
    const w = world();
    w.projects.push(project("prj_hidden", "Hidden", { archived: true }));
    w.sessions.push(
      summary("ses_error", "prj_hidden", "Hidden error", { status: "error" }),
      summary("ses_archived", "prj_a", "Archived", { archived: true, status: "waiting" }),
      summary("ses_busy", "prj_b", "Busy", { status: "running" }),
    );
    w.render();
    const user = await ready();
    await user.keyboard("]a");
    expect(message()).toBe("Nothing needs your attention");
    expect(window.location.hash).toBe("");
  });

  it("lists both keys when searching for attention in help", async () => {
    world().render();
    const user = await ready();
    await user.keyboard("?");
    const dialog = within(await screen.findByRole("dialog", { name: "Keys" }));
    expect(dialog.getByTestId("key-filter")).toBe(active());
    await user.keyboard("attention");
    expect(dialog.getByText("]a")).toBeTruthy();
    expect(dialog.getByText("[a")).toBeTruthy();
    expect(dialog.queryByText("]s")).toBeNull();
  });
});

describe("a new session", () => {
  it(":ask opens Questions without choosing a project", async () => {
    world().render();
    const user = await ready();
    await user.keyboard(":ask{Enter}");
    await screen.findByRole("textbox", { name: "Your question" });
    expect(window.location.hash).toBe("#/p/prj_questions");
  });

  it("gn opens the dialog on the project shown", async () => {
    window.location.hash = "#/p/prj_c";
    world().render();
    const user = await ready();
    await user.keyboard("gn");
    const dialog = await screen.findByRole("dialog", { name: "New session" });
    expect((within(dialog).getByLabelText("Project") as HTMLSelectElement).value).toBe("prj_c");
  });

  it(":new chooses the agent, and completes agent names", async () => {
    world().render();
    const user = await ready();
    await user.keyboard(":new ot{Tab}");
    expect((screen.getByTestId("command-line") as HTMLInputElement).value).toBe("new other ");
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "New session" });
    await waitFor(() =>
      expect(
        (within(dialog).getByRole("radio", { name: /Other agent/ }) as HTMLInputElement).checked,
      ).toBe(true),
    );
  });
});

describe(":connect", () => {
  it("switches to a saved server by name, and says when there is none", async () => {
    const w = world();
    const app = renderApp({
      connectorFor: w.server.connectorFor,
      saved: [savedServer("act_good"), { id: "s_two", name: "spare", url: "ws://spare.test/ws" }],
    });
    const user = await ready();
    await command(user, "connect devbox");
    expect(message()).toBe("Already on devbox");
    await command(user, "connect nowhere");
    expect(message()).toBe("No saved server: nowhere");
    await command(user, "connect sp");
    await waitFor(() => expect(app.services.servers.getSnapshot().currentId).toBe("s_two"));
  });
});

describe(":project, :trust and :untrust", () => {
  it("Ctrl-o returns from :project immediately, and Ctrl-i revisits the project", async () => {
    window.location.hash = "#/s/ses_3";
    world().render();
    const user = await ready();
    await command(user, "project");
    await screen.findByRole("heading", { name: "beta" });
    await user.keyboard("{Control>}o{/Control}");
    await screen.findByRole("heading", { name: "Write the guide" });
    await user.keyboard("{Control>}i{/Control}");
    await screen.findByRole("heading", { name: "beta" });
    expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL");
    await user.keyboard("i");
    expect(active()).toBe(screen.getByRole("textbox", { name: "New session" }));
  });

  it(":trust opens the trust dialog for a project with configuration of its own", async () => {
    window.location.hash = "#/p/prj_b";
    world().render();
    const user = await ready();
    await command(user, "trust");
    await screen.findByRole("dialog", { name: "Trust this project" });
  });

  it(":untrust asks, with Cancel focused, and q closes it like Esc", async () => {
    window.location.hash = "#/p/prj_c";
    const w = world();
    w.render();
    const user = await ready();
    await command(user, "untrust");
    const dialog = await screen.findByRole("dialog", { name: "Revoke trust" });
    expect(active()).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.keyboard("q");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(w.calls("project/trust")).toHaveLength(0);
    // Not trusted: nothing to withdraw.
    window.location.hash = "#/p/prj_a";
    await screen.findByRole("heading", { name: "alpha" });
    screen.getByRole("main").focus();
    await command(user, "untrust");
    expect(message()).toBe("Not trusted");
  });
});

describe("the sidebar's side", () => {
  const follows = (a: Element, b: Element) =>
    (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;

  it("is the right by default; :sidebar says it and moves it, the main area kept", async () => {
    world().render();
    const user = await ready();
    const main = screen.getByRole("main");
    // Drawn in the order they are seen: the main area, then the sidebar.
    expect(screen.getByTestId("sidebar").dataset.side).toBe("right");
    expect(follows(main, screen.getByTestId("sidebar"))).toBe(true);
    await command(user, "sidebar");
    expect(message()).toBe("The sidebar is on the right");

    await command(user, "sidebar left");
    await waitFor(() => expect(screen.getByTestId("sidebar").dataset.side).toBe("left"));
    expect(follows(screen.getByTestId("sidebar"), main)).toBe(true);
    // The same main area, not a new one: what it shows is not started again.
    expect(screen.getByRole("main")).toBe(main);
    expect(window.localStorage.getItem(SIDEBAR_SIDE_KEY)).toBe("left");

    await command(user, "sidebar up");
    expect(message()).toBe("Not a side: up (left or right)");
    await command(user, "sidebar right");
    await waitFor(() => expect(screen.getByTestId("sidebar").dataset.side).toBe("right"));
    expect(window.localStorage.getItem(SIDEBAR_SIDE_KEY)).toBeNull();
  });
});

describe("the drawer on a narrow window", () => {
  it("l with no pane to the right opens it; h closes it", async () => {
    world().render();
    const user = await ready();
    // A narrow window: the sidebar column is not drawn.
    const column = screen.getByTestId("sidebar");
    Object.defineProperty(column, "checkVisibility", { value: () => false });
    // The sidebar is on the right: h opens nothing.
    await user.keyboard("h");
    expect(
      within(screen.getByTestId("sidebar-drawer")).queryByRole("link", { name: /Write the guide/ }),
    ).toBeNull();
    await user.keyboard("l");
    const drawer = screen.getByTestId("sidebar-drawer");
    const panel = within(drawer).getByRole("complementary", { name: "Sidebar" });
    await within(panel).findByRole("link", { name: /Write the guide/ });
    expect(active()).toBe(panel);
    await user.keyboard("j");
    expect(panel.contains(active())).toBe(true);
    expect(active().getAttribute("data-keys-row")).not.toBeNull();
    await user.keyboard("h");
    await waitFor(() =>
      expect(within(drawer).queryByRole("link", { name: /Write the guide/ })).toBeNull(),
    );
    // l on a session opens it and closes the drawer.
    await user.keyboard("l");
    await within(panel).findByRole("link", { name: /Write the guide/ });
    await user.keyboard("ggjjjl");
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_2"));
    expect(within(drawer).queryByRole("link", { name: /Write the guide/ })).toBeNull();
  });

  it("on the left: h with no pane to the left opens it; l on a row that opens nothing closes it", async () => {
    window.localStorage.setItem(SIDEBAR_SIDE_KEY, "left");
    world().render();
    const user = await ready();
    // A narrow window: the sidebar column is not drawn.
    const column = screen.getByTestId("sidebar");
    Object.defineProperty(column, "checkVisibility", { value: () => false });
    await user.keyboard("h");
    const drawer = screen.getByTestId("sidebar-drawer");
    const panel = within(drawer).getByRole("complementary", { name: "Sidebar" });
    await within(panel).findByRole("link", { name: /Write the guide/ });
    expect(active()).toBe(panel);
    await user.keyboard("j");
    expect(panel.contains(active())).toBe(true);
    expect(active().getAttribute("data-keys-row")).not.toBeNull();
    await user.keyboard("ggj");
    expect(active().getAttribute("data-keys-row")).toBe("add-project");
    await user.keyboard("l");
    await waitFor(() =>
      expect(within(drawer).queryByRole("link", { name: /Write the guide/ })).toBeNull(),
    );
    // l on a session opens it and closes the drawer.
    await user.keyboard("h");
    await within(panel).findByRole("link", { name: /Write the guide/ });
    await user.keyboard("ggjjjl");
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_2"));
    expect(within(drawer).queryByRole("link", { name: /Write the guide/ })).toBeNull();
  });
});

describe("with the Vim keys off", () => {
  it("binds none of these", async () => {
    window.localStorage.setItem("agentcode.web.keys.enabled", "off");
    world().render();
    await within(screen.getByTestId("sidebar")).findByRole("link", { name: /Write the guide/ });
    screen.getByRole("main").focus();
    const user = userEvent.setup();
    await user.keyboard("gs]sgnh");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(window.location.hash).toBe("");
    expect(within(screen.getByTestId("sidebar-drawer")).queryByRole("navigation")).toBeNull();
  });
});
