// The prompt with the Vim keys on (docs/keyboard.md 3.5): Ctrl-s sends, Ctrl-p and Ctrl-n (and
// Ctrl-k, Ctrl-j) walk the history, Esc leaves for the conversation, `ga` and `:attachments`
// remove what is attached, `:attach` opens the file picker, and where a session opens.

import type { Item, Turn } from "@agentcode/protocol";
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { boxText } from "../../common/editor/testing";
import { openSession, resetComposerState, SESSION_ID, TURN_ID } from "./test-session";

beforeEach(resetComposerState);
afterEach(() => vi.restoreAllMocks());

const HISTORY = "agentcode.web.composer.history.v1";

function pngFile(): File {
  const b64 =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
  return new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], "dot.png", {
    type: "image/png",
  });
}

function doneTurn(): Turn {
  return {
    id: TURN_ID,
    index: 0,
    session_id: SESSION_ID,
    started_at: "2026-01-01T00:00:00.000Z",
    status: "completed",
    usage: {},
  } as Turn;
}

function reply(text: string, n: number): Item {
  return {
    id: `itm_r${n}`,
    turn_id: TURN_ID,
    kind: "agent_message",
    status: "completed",
    created_at: `2026-01-01T00:00:0${n}.000Z`,
    text,
  } as Item;
}

async function prompt(): Promise<HTMLElement> {
  return (await screen.findByLabelText("Prompt")) as HTMLElement;
}

const cursorText = () => document.activeElement?.closest("[data-keys-row]")?.textContent ?? "";

describe("in the prompt", () => {
  it("sends with Ctrl-s", async () => {
    const s = await openSession({ handler: () => ({ turn_id: TURN_ID }) });
    const user = userEvent.setup();
    const box = await prompt();
    box.focus();
    await user.keyboard("hello{Control>}s{/Control}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
  });

  it("walks the history with Ctrl-p and Ctrl-n, and Ctrl-k and Ctrl-j", async () => {
    window.localStorage.setItem(HISTORY, JSON.stringify(["first", "second"]));
    await openSession();
    const user = userEvent.setup();
    const box = await prompt();
    box.focus();
    await user.keyboard("draft");
    await user.keyboard("{Control>}p{/Control}");
    expect(boxText(box)).toBe("second");
    await user.keyboard("{Control>}k{/Control}");
    expect(boxText(box)).toBe("first");
    await user.keyboard("{Control>}n{/Control}");
    expect(boxText(box)).toBe("second");
    await user.keyboard("{Control>}j{/Control}");
    expect(boxText(box)).toBe("draft");
  });

  it("leaves the prompt for the latest reply on the second Esc", async () => {
    await openSession({ turns: [doneTurn()], items: [reply("one", 1), reply("two", 2)] });
    await waitFor(() => expect(cursorText()).toContain("two"));
    const user = userEvent.setup();
    await user.keyboard("k");
    await waitFor(() => expect(cursorText()).toContain("one"));
    await user.keyboard("i");
    expect(document.activeElement).toBe(await prompt());
    // The first Esc is the prompt's own NORMAL mode; the second leaves it.
    await user.keyboard("{Escape}");
    expect(document.activeElement).toBe(await prompt());
    expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(cursorText()).toContain("two"));
  });
});

describe("attachments", () => {
  it("are removed with ga and :attachments", async () => {
    await openSession();
    const user = userEvent.setup();
    await user.upload(screen.getByTestId("image-picker"), pngFile());
    await screen.findByRole("list", { name: "Attachments" });
    (await prompt()).focus();
    await user.keyboard("{Escape}ga");
    await waitFor(() => expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull());
    expect(screen.getByTestId("key-message").textContent).toBe("Attachments removed");
    await user.upload(screen.getByTestId("image-picker"), pngFile());
    await screen.findByRole("list", { name: "Attachments" });
    await user.keyboard(":attachments{Enter}");
    await waitFor(() => expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull());
    await user.keyboard("ga");
    expect(screen.getByTestId("key-message").textContent).toBe("Nothing is attached");
  });

  it(":attach opens the file picker", async () => {
    await openSession();
    // An empty session opens in the prompt: out of it first.
    const box = await prompt();
    await waitFor(() => expect(document.activeElement).toBe(box));
    const picker = screen.getByTestId("image-picker") as HTMLInputElement;
    const click = vi.spyOn(picker, "click");
    const user = userEvent.setup();
    await user.keyboard("{Escape}:attach{Enter}");
    expect(click).toHaveBeenCalledTimes(1);
  });
});

describe("where a session opens", () => {
  it("in the prompt when nothing has happened yet", async () => {
    await openSession();
    const box = await prompt();
    await waitFor(() => expect(document.activeElement).toBe(box));
  });

  it("on the last item otherwise", async () => {
    await openSession({ turns: [doneTurn()], items: [reply("one", 1), reply("two", 2)] });
    await waitFor(() => expect(cursorText()).toContain("two"));
  });

  it("where it did before, with the Vim keys off", async () => {
    await openSession({ keysOff: true });
    const box = await prompt();
    await new Promise((r) => setTimeout(r, 50));
    expect(document.activeElement).not.toBe(box);
  });
});
