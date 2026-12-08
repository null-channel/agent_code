// The engine's own screens through the rendered app: hint mode, the command line with
// completion, the help, `K`, a view's keys that hold only sometimes, the bottom line and its
// slot, and the two switches of Settings > Keyboard.

import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { KEYS_ENABLED_KEY, WHICH_KEY_KEY } from "./settings";
import { asked, marks, renderKeysApp } from "./test-app";

const active = () => document.activeElement as HTMLElement;
const message = () => screen.getByTestId("key-message").textContent;

async function ready() {
  await screen.findByTestId("demo-pane");
  await screen.findByTestId("bottom-line");
}

describe("the bottom line", () => {
  it("shows the mode, and holds the slot a view fills", async () => {
    renderKeysApp();
    await ready();
    const line = screen.getByTestId("bottom-line");
    expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL");
    const slot = screen.getByTestId("bottom-line-slot");
    await waitFor(() => expect(within(slot).queryByTestId("demo-strip")).not.toBeNull());
    expect(
      within(screen.getByTestId("demo-pane").parentElement as HTMLElement).queryByTestId(
        "demo-strip",
      ),
    ).toBeNull();
    // One line, and no list of keys in it.
    expect(line.textContent).not.toMatch(/press|Ctrl|\?/i);
  });
});

describe("hint mode", () => {
  it("labels what can be clicked; typing a label clicks it; Esc cancels", async () => {
    const { services } = renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("f");
    expect(screen.getByTestId("key-mode").textContent).toBe("HINT");
    const hint = services.keys.ui.getSnapshot().hint;
    const labels = screen.getByTestId("hint-layer").querySelectorAll("[data-hint-label]");
    expect(labels.length).toBe(hint?.targets.length);
    // Same length labels: none is the beginning of another.
    const lengths = new Set(hint?.targets.map((t) => t.label.length));
    expect(lengths.size).toBe(1);
    const note = hint?.targets.find((t) => t.el.getAttribute("aria-label") === "Note");
    expect(note).toBeDefined();
    await user.keyboard("{Escape}");
    expect(screen.queryByTestId("hint-layer")).toBeNull();
    expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL");

    await user.keyboard("f");
    await user.keyboard(note?.label ?? "");
    expect(active()).toBe(screen.getByRole("textbox", { name: "Note" }));
    expect(screen.getByTestId("key-mode").textContent).toBe("INSERT");

    await user.keyboard("{Escape}f");
    const open = services.keys.ui
      .getSnapshot()
      .hint?.targets.find((t) => t.el.textContent === "Open dialog");
    await user.keyboard(open?.label ?? "");
    expect(screen.getByRole("dialog", { name: "Read this" })).toBeTruthy();
  });

  it("can be asked for over a subset, with a handler of the view's own", async () => {
    const { services } = renderKeysApp();
    await ready();
    const links = Array.from(document.querySelectorAll<HTMLElement>("[data-keys-row] a"));
    const picked: HTMLElement[] = [];
    services.keys.hint(links.slice(1, 3), (el) => picked.push(el));
    const targets = services.keys.ui.getSnapshot().hint?.targets ?? [];
    expect(targets.map((t) => t.el)).toEqual(links.slice(1, 3));
    const user = userEvent.setup();
    await user.keyboard(targets[1]?.label ?? "");
    expect(picked).toEqual([links[2]]);
  });
});

describe("running a command line from a view", () => {
  it("runs it as if typed, without the command line or its history", async () => {
    const { services } = renderKeysApp();
    await ready();
    services.keys.run("settings keyboard");
    await waitFor(() => expect(window.location.hash).toBe("#/settings/keyboard"));
    expect(services.keys.ui.getSnapshot().command).toBeNull();
    expect(services.keys.historyEntry(1)).toBeNull();
    services.keys.run("nosuchthing");
    await waitFor(() =>
      expect(screen.getByTestId("key-message").textContent).toContain(
        "Not a command: :nosuchthing",
      ),
    );
    // Nothing happens while the keys are off.
    services.keys.settings.setEnabled(false);
    services.keys.run("settings servers");
    expect(window.location.hash).toBe("#/settings/keyboard");
  });
});

describe("a text field with modes of its own", () => {
  it("shows its mode in place of INSERT, and is left as Esc leaves a field", async () => {
    const { services } = renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jj");
    const row = active();
    await user.keyboard("i");
    const field = active();
    expect(field).not.toBe(row);
    await waitFor(() => expect(screen.getByTestId("key-mode").textContent).toBe("INSERT"));
    services.keys.fieldMode.set("VISUAL");
    await waitFor(() => expect(screen.getByTestId("key-mode").textContent).toBe("VISUAL"));
    // The field's own NORMAL mode opens the command line, and gets the focus back.
    services.keys.openCommand();
    await waitFor(() => expect(active()).toBe(screen.getByTestId("command-line")));
    await user.keyboard("{Escape}");
    await waitFor(() => expect(active()).toBe(field));
    services.keys.leaveField(field);
    await waitFor(() => expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL"));
    expect(active()).toBe(row);
    services.keys.fieldMode.set(null);
  });

  it("takes editable content for a text field by its attribute too", async () => {
    renderKeysApp();
    await ready();
    const box = document.createElement("div");
    box.setAttribute("contenteditable", "true");
    box.tabIndex = 0;
    document.body.append(box);
    box.focus();
    await waitFor(() => expect(screen.getByTestId("key-mode").textContent).toBe("INSERT"));
    box.remove();
  });
});

describe("the command line", () => {
  it("opens on :, completes with Tab, runs on Enter and gives the focus back", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jj:");
    const line = screen.getByTestId("command-line") as HTMLInputElement;
    expect(active()).toBe(line);
    expect(screen.queryByTestId("key-mode")).toBeNull();
    await user.keyboard("the{Tab}");
    expect(line.value).toBe("theme ");
    await user.keyboard("d{Tab}{Enter}");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(screen.queryByTestId("command-line")).toBeNull();
    expect(active().getAttribute("data-keys-row")).toBe("b");
  });

  it("shows a list when several fit, and goes round it", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("j:pick ap{Tab}");
    const line = screen.getByTestId("command-line") as HTMLInputElement;
    expect(line.value).toBe("pick apple");
    const list = screen.getByTestId("command-completions");
    expect(
      within(list)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["apple", "apricot"]);
    await user.keyboard("{Tab}");
    expect(line.value).toBe("pick apricot");
    // Esc closes the list first, then the line.
    await user.keyboard("{Escape}");
    expect(screen.queryByTestId("command-completions")).toBeNull();
    await user.keyboard("{Enter}");
    expect(message()).toBe("picked apricot");
  });

  it("says when a command is unknown or not available here, and runs :<number>", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard(":nope{Enter}");
    expect(message()).toBe("Not a command: :nope");
    // `pick` is the demo pane's: with the cursor outside the pane it is not live.
    screen.getByRole("button", { name: "Open dialog" }).focus();
    await user.keyboard(":pick x{Enter}");
    expect(message()).toBe("Not available here: :pick");
    await user.keyboard("j:3{Enter}");
    expect(active().getAttribute("data-keys-row")).toBe("c");
  });

  it("cancels on Esc, and on Backspace in an empty line", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard(":set{Escape}");
    expect(screen.queryByTestId("command-line")).toBeNull();
    await user.keyboard(":{Backspace}");
    expect(screen.queryByTestId("command-line")).toBeNull();
    await user.keyboard(":settings key{Tab}{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/settings/keyboard"));
  });
});

describe("the help", () => {
  it("leads with navigation and panels, then lists the local keys and searchable reference", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("j?");
    const dialog = screen.getByRole("dialog", { name: "Keys" });
    const sections = within(dialog)
      .getAllByRole("region")
      .map((s) => [s.getAttribute("aria-label"), s.hasAttribute("data-here")]);
    expect(sections.slice(0, 3)).toEqual([
      ["Navigation", false],
      ["Panels and tabs", false],
      ["Demo list", true],
    ]);
    const panels = within(dialog).getByRole("region", { name: "Panels and tabs" });
    for (const key of ["h", "l", "gb", "gc", "gt", "gT"]) {
      expect(within(panels).getByText(key)).toBeTruthy();
    }
    expect(sections).toContainEqual(["Anywhere", true]);
    expect(sections).toContainEqual(["Moving in any pane", true]);
    expect(sections).toContainEqual(["In a dialog", false]);
    // Keys a browser keeps for itself are marked.
    // (The engine's own six; a feature may mark more.)
    expect(
      within(dialog).getAllByText(/desktop app; a browser keeps this key/).length,
    ).toBeGreaterThanOrEqual(6);
    const filter = within(dialog).getByTestId("key-filter");
    expect(active()).toBe(filter);
    await user.keyboard("navigation");
    expect(within(dialog).getByRole("region", { name: "Navigation" })).toBeTruthy();
    expect(within(dialog).queryByText("No keys match.")).toBeNull();
    await user.clear(filter);
    await user.keyboard("theme");
    expect(
      within(dialog)
        .getAllByRole("region")
        .map((s) => s.getAttribute("aria-label")),
    ).toEqual(["Anywhere"]);
    expect(within(dialog).getByText(":theme")).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.keyboard("g?");
    expect(screen.getByRole("dialog", { name: "Keys" })).toBeTruthy();
  });
});

describe("a view's keys", () => {
  it("act where they are scoped and decline where they do not apply", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jjx");
    expect(marks).toEqual(["b"]);
    expect(message()).toBe("marked b");
    // `a` is bound only while there is a question.
    const row = active();
    expect(fireEvent.keyDown(row, { key: "a" })).toBe(true);
    asked.open = true;
    expect(fireEvent.keyDown(row, { key: "a" })).toBe(false);
    expect(message()).toBe("answered");
  });

  it("may bind Esc where nothing else uses it", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("j{Escape}");
    expect(message()).toBe("left the list");
    // Half-typed keys go first, without the view hearing it.
    await user.keyboard("x2g{Escape}");
    expect(message()).toBe("marked a");
  });

  it("i in a row that holds a field types into that field", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jljj");
    expect(active().getAttribute("data-keys-row")).toBe("o3");
    await user.keyboard("i");
    expect(active()).toBe(screen.getByRole("textbox", { name: "Row field" }));
  });

  it("K shows what hovering would show", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    screen.getByRole("button", { name: "Yesterday" }).focus();
    await user.keyboard("K");
    expect(message()).toBe("Tuesday 1 December 2026, 10:00");
  });

  it("gu and g, go to the usage page and settings", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("gu");
    await waitFor(() => expect(window.location.hash).toBe("#/usage"));
    await user.keyboard("g,");
    await waitFor(() => expect(window.location.hash).toBe("#/settings"));
  });
});

describe("Settings > Keyboard", () => {
  it("turns the keys off: no mode, no bottom line, no key taken, the slot inline", async () => {
    renderKeysApp("#/settings/keyboard");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    const main = screen.getByTestId("keys-enabled") as HTMLInputElement;
    expect(main.checked).toBe(true);
    await user.click(main);
    expect(window.localStorage.getItem(KEYS_ENABLED_KEY)).toBe("off");
    expect(screen.queryByTestId("bottom-line")).toBeNull();
    window.location.hash = "#/demo";
    await screen.findByTestId("demo-pane");
    document.body.focus();
    for (const key of ["j", ":", "f", "?", "G", "i"]) {
      expect(fireEvent.keyDown(document.body, { key })).toBe(true);
    }
    expect(screen.queryByTestId("command-line")).toBeNull();
    expect(screen.queryByTestId("hint-layer")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByTestId("row-a").hasAttribute("tabindex")).toBe(false);
    expect(
      screen.getByTestId("demo-pane").parentElement?.querySelector("[data-testid=demo-strip]"),
    ).not.toBeNull();
  });

  it("starts off when stored off", async () => {
    window.localStorage.setItem(KEYS_ENABLED_KEY, "off");
    renderKeysApp();
    await screen.findByTestId("demo-pane");
    expect(screen.queryByTestId("bottom-line")).toBeNull();
    expect(fireEvent.keyDown(document.body, { key: "j" })).toBe(true);
    expect(document.activeElement).toBe(document.body);
  });

  it("lists what can follow a prefix only when its switch is on", async () => {
    renderKeysApp("#/settings/keyboard");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    const which = screen.getByTestId("keys-which-key") as HTMLInputElement;
    expect(which.checked).toBe(false);
    screen.getByRole("main").focus();
    await user.keyboard("g");
    await new Promise((r) => setTimeout(r, 800));
    expect(screen.queryByTestId("which-key")).toBeNull();
    await user.keyboard("{Escape}");
    await user.click(which);
    expect(window.localStorage.getItem(WHICH_KEY_KEY)).toBe("on");
    screen.getByRole("main").focus();
    await user.keyboard("g");
    const list = await screen.findByTestId("which-key");
    expect(list.textContent).toContain("Usage page");
    expect(list.textContent).toContain("Settings");
    await user.keyboard("{Escape}");
    expect(screen.queryByTestId("which-key")).toBeNull();
  });

  it("lists every key and command", async () => {
    renderKeysApp("#/settings/keyboard");
    await screen.findByTestId("bottom-line");
    const list = screen.getByTestId("key-list");
    expect(within(list).getByRole("region", { name: "Anywhere" })).toBeTruthy();
    expect(within(list).getByRole("region", { name: "Demo list" })).toBeTruthy();
    expect(within(list).getByText(":settings")).toBeTruthy();
  });
});
