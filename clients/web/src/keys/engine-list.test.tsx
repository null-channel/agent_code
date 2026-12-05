// The engine through the rendered app: the list keys on a marked pane, the cursor as focus
// and its memory, moving between panes, a row model, and where keys do not act (a text
// field, a control's own keys, a dialog).

import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { SIDEBAR_SIDE_KEY } from "../app/layout";
import { renderKeysApp, rowsStore } from "./test-app";

const active = () => document.activeElement as HTMLElement;
const activeRow = () => active().getAttribute("data-keys-row");

async function ready() {
  await screen.findByTestId("demo-pane");
  await screen.findByTestId("bottom-line");
}

describe("the list keys on a marked pane", () => {
  it("move the cursor, which is the focus, with counts", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("j");
    expect(activeRow()).toBe("a");
    await user.keyboard("j");
    expect(activeRow()).toBe("b");
    await user.keyboard("2j");
    expect(activeRow()).toBe("d");
    await user.keyboard("k");
    expect(activeRow()).toBe("c");
    await user.keyboard("G");
    expect(activeRow()).toBe("e");
    await user.keyboard("gg");
    expect(activeRow()).toBe("a");
    await user.keyboard("4G");
    expect(activeRow()).toBe("d");
    await user.keyboard("9j");
    expect(activeRow()).toBe("e");
    // The count and keys typed so far show next to the mode.
    await user.keyboard("1");
    expect(screen.getByTestId("key-pending").textContent).toBe("1");
    await user.keyboard("2g");
    expect(screen.getByTestId("key-pending").textContent).toBe("12g");
    await user.keyboard("{Escape}");
    expect(screen.queryByTestId("key-pending")).toBeNull();
    expect(activeRow()).toBe("e");
  });

  it("keeps one tab stop per pane, on the cursor's row", async () => {
    renderKeysApp();
    await ready();
    const pane = screen.getByTestId("demo-pane");
    await waitFor(() => expect(screen.getByTestId("row-a").getAttribute("tabindex")).toBe("0"));
    expect(screen.getByTestId("row-b").getAttribute("tabindex")).toBe("-1");
    const user = userEvent.setup();
    await user.keyboard("jjj");
    const stops = Array.from(pane.querySelectorAll("[data-keys-row]")).map((r) =>
      r.getAttribute("tabindex"),
    );
    expect(stops).toEqual(["-1", "-1", "0", "-1", "-1"]);
  });

  it("acts on the row with Enter and copies it with yy", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jj{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/demo/b"));
    window.location.hash = "#/demo";
    await screen.findByTestId("demo-pane");
    await user.keyboard("jyy");
    await waitFor(() => expect(screen.getByTestId("key-message").textContent).toBe("Copied"));
    expect(await navigator.clipboard.readText()).toBe("Open b");
  });

  it("lands on the nearest row when the cursor's row goes away", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jjj");
    expect(activeRow()).toBe("c");
    act(() => rowsStore.set(["a", "b", "d", "e"]));
    await waitFor(() => expect(activeRow()).toBe("d"));
    act(() => rowsStore.set([]));
    await waitFor(() => expect(active()).toBe(screen.getByTestId("demo-pane")));
  });
});

describe("panes", () => {
  it("h and l move between panes and each remembers its row", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jjj");
    expect(activeRow()).toBe("c");
    await user.keyboard("l");
    expect(activeRow()).toBe("o1");
    await user.keyboard("j");
    expect(activeRow()).toBe("o2");
    await user.keyboard("h");
    expect(activeRow()).toBe("c");
    // Nothing lies to the left of the first pane: the sidebar is on the right.
    await user.keyboard("h");
    expect(activeRow()).toBe("c");
    await user.keyboard("ll");
    // The sidebar: one of its rows when it has any, else the pane itself.
    expect(screen.getByTestId("sidebar").contains(active())).toBe(true);
    await user.keyboard("h");
    expect(activeRow()).toBe("o2");
    await user.keyboard("{Control>}w{/Control}h");
    expect(activeRow()).toBe("c");
    await user.keyboard("{Control>}w{/Control}p");
    expect(activeRow()).toBe("o2");
    await user.keyboard("{Control>}w{/Control}w");
    expect(screen.getByTestId("sidebar").contains(active())).toBe(true);
    // Round from the last pane to the first.
    await user.keyboard("{Control>}w{/Control}w");
    expect(activeRow()).toBe("c");
  });

  it("with the sidebar on the left, h from the first pane is the sidebar", async () => {
    window.localStorage.setItem(SIDEBAR_SIDE_KEY, "left");
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jjj");
    expect(activeRow()).toBe("c");
    await user.keyboard("lj");
    expect(activeRow()).toBe("o2");
    // Nothing lies to the right of the last pane.
    await user.keyboard("l");
    expect(activeRow()).toBe("o2");
    await user.keyboard("hh");
    expect(screen.getByTestId("sidebar").contains(active())).toBe(true);
    // Back with the pane key: on a sidebar row, plain `l` opens what the row is.
    await user.keyboard("{Control>}w{/Control}l");
    expect(activeRow()).toBe("c");
    await user.keyboard("{Control>}w{/Control}l");
    expect(activeRow()).toBe("o2");
    // Round from the last pane to the first.
    await user.keyboard("{Control>}w{/Control}w");
    expect(screen.getByTestId("sidebar").contains(active())).toBe(true);
  });
});

describe("a pane with its own row model", () => {
  it("moves through the model, not only the rows in the page", async () => {
    renderKeysApp("#/virtual");
    const pane = await screen.findByTestId("virtual-pane");
    await screen.findByTestId("bottom-line");
    expect(pane.querySelectorAll("[data-keys-row]").length).toBe(3);
    const user = userEvent.setup();
    await user.keyboard("j");
    await waitFor(() => expect(activeRow()).toBe("r0"));
    await user.keyboard("G");
    await waitFor(() => expect(activeRow()).toBe("r99"));
    await user.keyboard("40G");
    await waitFor(() => expect(activeRow()).toBe("r39"));
    await user.keyboard("2j");
    await waitFor(() => expect(activeRow()).toBe("r41"));
    await user.keyboard("gg");
    await waitFor(() => expect(activeRow()).toBe("r0"));
  });
});

describe("where the keys do not act", () => {
  it("types in a text field; Esc leaves it for NORMAL", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    const note = screen.getByRole("textbox", { name: "Note" });
    await user.click(note);
    expect(screen.getByTestId("key-mode").textContent).toBe("INSERT");
    await user.keyboard("jjk:f");
    expect((note as HTMLInputElement).value).toBe("jjk:f");
    expect(screen.queryByTestId("command-line")).toBeNull();
    await user.keyboard("{Escape}");
    expect(active()).not.toBe(note);
    await waitFor(() => expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL"));
  });

  it("reads Ctrl-[ as Esc: it leaves a field and closes a dialog", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    const note = screen.getByRole("textbox", { name: "Note" });
    await user.click(note);
    await user.keyboard("{Control>}[[{/Control}");
    expect(active()).not.toBe(note);
    await user.click(screen.getByRole("button", { name: "Open dialog" }));
    expect(screen.getByRole("dialog")).toBeTruthy();
    await user.keyboard("{Control>}[[{/Control}");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("i and gi go to the view's prompt", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("i");
    expect(active()).toBe(screen.getByRole("textbox", { name: "Prompt" }));
    await user.keyboard("{Escape}gi");
    expect(active()).toBe(screen.getByRole("textbox", { name: "Prompt" }));
  });

  it("leaves Enter and Space to a focused button, and Alt and Ctrl keys alone", async () => {
    renderKeysApp();
    await ready();
    const button = screen.getByRole("button", { name: "Open dialog" });
    button.focus();
    expect(fireEvent.keyDown(button, { key: "Enter" })).toBe(true);
    expect(fireEvent.keyDown(button, { key: "j", altKey: true })).toBe(true);
    expect(fireEvent.keyDown(button, { key: "j", metaKey: true })).toBe(true);
    // An unbound key is left to the page; a bound one is taken.
    expect(fireEvent.keyDown(button, { key: "Q" })).toBe(true);
    expect(fireEvent.keyDown(button, { key: "j" })).toBe(false);
  });

  it("leaves a key that something handled first", async () => {
    renderKeysApp();
    await ready();
    const pane = screen.getByTestId("demo-pane");
    const ev = new KeyboardEvent("keydown", { key: "j", bubbles: true, cancelable: true });
    ev.preventDefault();
    pane.dispatchEvent(ev);
    expect(activeRow()).toBeNull();
  });

  it("in a dialog only the dialog's keys are live, and Escape is the dialog's", async () => {
    renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.keyboard("jj");
    expect(activeRow()).toBe("b");
    await user.click(screen.getByRole("button", { name: "Open dialog" }));
    const dialog = screen.getByRole("dialog", { name: "Read this" });
    expect(dialog.contains(active())).toBe(true);
    // The view's keys and the page's are not live: nothing behind the dialog moves.
    await user.keyboard("jxl");
    expect(dialog.contains(active())).toBe(true);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Open dialog" }));
    await user.keyboard("q");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(active()).toBe(screen.getByRole("button", { name: "Open dialog" }));
  });

  it("hint mode in a dialog labels the dialog only", async () => {
    const { services } = renderKeysApp();
    await ready();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Open dialog" }));
    const dialog = screen.getByRole("dialog", { name: "Read this" });
    await user.keyboard("f");
    const hint = services.keys.ui.getSnapshot().hint;
    expect(hint).not.toBeNull();
    for (const t of hint?.targets ?? []) expect(dialog.contains(t.el)).toBe(true);
    const inside = hint?.targets.find((t) => t.el.textContent === "Inside");
    expect(inside).toBeDefined();
    await user.keyboard(inside?.label ?? "");
    expect(active()).toBe(within(dialog).getByRole("button", { name: "Inside" }));
  });
});
