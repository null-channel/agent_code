// The prompt as a Vim editor (docs/keyboard.md 8), through the session's composer: what a
// simulated page can honestly show (key events, the text, the mode, the focus). Layout, the
// block cursor and the styles are the browser walks' (clients/desktop/e2e).

import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { boxText } from "../../common/editor/testing";
import { openSession, resetComposerState, runningTurn, TURN_ID } from "./test-session";

beforeEach(resetComposerState);
afterEach(() => vi.restoreAllMocks());

const HISTORY = "agentcode.web.composer.history.v1";

async function prompt(): Promise<HTMLElement> {
  return screen.findByLabelText("Prompt");
}

const mode = () => screen.getByTestId("key-mode").textContent;

/** An empty session opens with the caret in its prompt. */
async function inPrompt(): Promise<HTMLElement> {
  const box = await prompt();
  await waitFor(() => expect(document.activeElement).toBe(box));
  return box;
}

function pngFile(): File {
  const b64 =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
  return new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], "dot.png", {
    type: "image/png",
  });
}

describe("the prompt editor", () => {
  it("is the prompt while the Vim keys are on", async () => {
    await openSession();
    const box = await prompt();
    expect(box.tagName).not.toBe("TEXTAREA");
    expect(box.getAttribute("contenteditable")).toBe("true");
    expect(box.hasAttribute("data-keys-prompt")).toBe(true);
    expect(box.getAttribute("role")).toBe("combobox");
    expect(box.getAttribute("aria-placeholder")).toBe("Ask the agent");
  });

  it("edits with Vim's keys and sends exactly the edited text with Enter in NORMAL", async () => {
    const s = await openSession({ handler: () => ({ turn_id: TURN_ID }) });
    const box = await inPrompt();
    const user = userEvent.setup();
    expect(mode()).toBe("INSERT");
    await user.keyboard("fix the old bug");
    await user.keyboard("{Escape}");
    expect(mode()).toBe("NORMAL");
    expect(document.activeElement).toBe(box);
    // A motion and an operator; undo and redo.
    await user.keyboard("bbdw");
    expect(boxText(box)).toBe("fix the bug");
    await user.keyboard("u");
    expect(boxText(box)).toBe("fix the old bug");
    await user.keyboard("{Control>}r{/Control}");
    expect(boxText(box)).toBe("fix the bug");
    // A Visual selection, and an operator on it.
    await user.keyboard("0ve");
    expect(mode()).toBe("VISUAL");
    await user.keyboard("U");
    expect(mode()).toBe("NORMAL");
    expect(boxText(box)).toBe("FIX the bug");
    // `.` repeats the last change, a count too.
    await user.keyboard("$x.");
    expect(boxText(box)).toBe("FIX the b");
    expect(s.calls("turn/start")).toHaveLength(0);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    expect(s.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "FIX the b" }]);
    await waitFor(() => expect(boxText(box)).toBe(""));
  });

  it("adds a line with Shift+Enter in INSERT and sends with Enter", async () => {
    const s = await openSession({ handler: () => ({ turn_id: TURN_ID }) });
    const box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("one{Shift>}{Enter}{/Shift}two");
    expect(boxText(box)).toBe("one\ntwo");
    expect(mode()).toBe("INSERT");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    expect(s.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "one\ntwo" }]);
    expect(mode()).toBe("INSERT");
  });

  it("sends with Ctrl-s from Visual mode", async () => {
    const s = await openSession({ handler: () => ({ turn_id: TURN_ID }) });
    await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("all of it{Escape}v");
    expect(mode()).toBe("VISUAL");
    await user.keyboard("{Control>}s{/Control}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
  });

  it("drops a half-typed command on Esc, and leaves on the next", async () => {
    await openSession();
    const box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("keep this{Escape}d");
    await user.keyboard("{Escape}");
    expect(document.activeElement).toBe(box);
    // The `d` was dropped: `w` only moves.
    await user.keyboard("0w");
    expect(boxText(box)).toBe("keep this");
    await user.keyboard("{Escape}");
    expect(document.activeElement).not.toBe(box);
    expect(mode()).toBe("NORMAL");
    expect(boxText(box)).toBe("keep this");
  });

  it("leaves with Ctrl-w k from NORMAL", async () => {
    await openSession();
    const box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("{Escape}{Control>}w{/Control}k");
    expect(document.activeElement).not.toBe(box);
  });

  it("opens the app's command line with : in NORMAL, and gets the focus back in NORMAL", async () => {
    await openSession();
    const box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("text{Escape}:");
    expect(document.activeElement).toBe(screen.getByTestId("command-line"));
    await user.keyboard("{Escape}");
    await waitFor(() => expect(document.activeElement).toBe(box));
    expect(mode()).toBe("NORMAL");
    expect(boxText(box)).toBe("text");
    // In INSERT `:` is typed.
    await user.keyboard("A: more");
    expect(boxText(box)).toBe("text: more");
  });

  it("searches its text with / in NORMAL, and comes back from the search line in NORMAL", async () => {
    await openSession();
    const box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("fix the old bug{Escape}0/");
    // Vim's own search line, inside the editor, has the focus.
    const line = document.activeElement as HTMLElement;
    expect(line.tagName).toBe("INPUT");
    expect(box.closest(".cm-editor")?.contains(line)).toBe(true);
    await user.keyboard("old");
    fireEvent.keyDown(line, { key: "Enter", code: "Enter", keyCode: 13, which: 13 });
    fireEvent.keyUp(line, { key: "Enter", code: "Enter", keyCode: 13, which: 13 });
    await waitFor(() => expect(document.activeElement).toBe(box));
    // Still NORMAL, the cursor on the match: D deletes from there.
    expect(mode()).toBe("NORMAL");
    await user.keyboard("D");
    expect(boxText(box)).toBe("fix the ");
  });

  it("is in INSERT whenever it gets the focus: i from the app, a click", async () => {
    await openSession();
    const box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("{Escape}{Escape}");
    expect(document.activeElement).not.toBe(box);
    await user.keyboard("i");
    expect(document.activeElement).toBe(box);
    expect(mode()).toBe("INSERT");
    await user.keyboard("typed{Escape}{Escape}");
    await user.click(box);
    expect(mode()).toBe("INSERT");
    await user.keyboard("!");
    expect(boxText(box)).toContain("!");
  });

  it("pastes with Ctrl-v in NORMAL: the key is the browser's, not Vim's", async () => {
    await openSession();
    const box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("{Escape}");
    // Not taken: the browser pastes. Vim does not start blockwise Visual mode.
    expect(fireEvent.keyDown(box, { key: "v", ctrlKey: true })).toBe(true);
    expect(mode()).toBe("NORMAL");
    fireEvent.paste(box, { clipboardData: { files: [pngFile()], getData: () => "" } });
    await screen.findByRole("list", { name: "Attachments" });
    expect(boxText(box)).toBe("");
  });

  it("steps through the history with Ctrl-p in NORMAL, and stops the turn with Ctrl-c", async () => {
    window.localStorage.setItem(HISTORY, JSON.stringify(["earlier"]));
    const s = await openSession({ turns: [runningTurn()] });
    const box = await prompt();
    box.focus();
    const user = userEvent.setup();
    await user.keyboard("{Escape}{Control>}p{/Control}");
    expect(boxText(box)).toBe("earlier");
    expect(mode()).toBe("NORMAL");
    await user.keyboard("{Control>}c{/Control}");
    await waitFor(() => expect(s.calls("turn/interrupt")).toHaveLength(1));
  });

  it("offers completion while typing only", async () => {
    await openSession();
    await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("/co");
    await screen.findByRole("listbox", { name: "Commands" });
    // Esc closes the list first, then is Vim's.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
    expect(mode()).toBe("INSERT");
    await user.keyboard("{Escape}");
    expect(mode()).toBe("NORMAL");
    // In NORMAL, on the same word, no list.
    await user.keyboard("h");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("keeps the draft when the Vim keys are switched off and on", async () => {
    const s = await openSession();
    let box = await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("half a thought");
    act(() => s.services.keys.settings.setEnabled(false));
    box = await screen.findByLabelText("Prompt");
    expect(box.tagName).toBe("TEXTAREA");
    expect(boxText(box)).toBe("half a thought");
    await user.click(box);
    await user.keyboard(", finished");
    act(() => s.services.keys.settings.setEnabled(true));
    await waitFor(() => expect(screen.getByLabelText("Prompt").tagName).not.toBe("TEXTAREA"));
    expect(boxText(screen.getByLabelText("Prompt"))).toBe("half a thought, finished");
  });

  it("is listed in the help", async () => {
    await openSession();
    await inPrompt();
    const user = userEvent.setup();
    await user.keyboard("{Escape}{Escape}?");
    const list = await screen.findByTestId("key-list");
    expect(list.querySelector('section[aria-label="Prompt editor"]')).not.toBeNull();
  });
});
