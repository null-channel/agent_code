// The conversation's Vim keys through the whole app (docs/keyboard.md 3.3): moving through a
// long virtualised conversation by its row model, turns, folds, copying, links and the turn
// commands. jsdom has no layout: `fakeLayout` gives the list a 400 px viewport and 40 px
// rows, so only a screenful of the rows is in the page.

import type { Turn } from "@agentcode/protocol";
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { defineKeys } from "../../common/hooks/keys";
import { conversation, cursorRow, cursorText, openConversation, SID } from "./test-app";
import { agentText, turn } from "./test-builders";
import { fakeLayout } from "./test-helpers";

const DIFF = defineKeys({ section: "Test", commands: { diff: "Stand-in" } });

let restore: () => void = () => {};
beforeEach(() => {
  restore = fakeLayout(400, 40);
});
afterEach(() => restore());

const drawn = () => document.querySelectorAll("[data-keys-row]").length;

describe("moving through a long conversation", () => {
  it("opens on the last item and moves through rows that are not drawn", async () => {
    await openConversation(conversation(30));
    await waitFor(() => expect(cursorText()).toContain("reply 30.3"));
    // Only a screenful is in the page.
    expect(drawn()).toBeLessThan(60);
    const user = userEvent.setup();
    await user.keyboard("k");
    await waitFor(() => expect(cursorText()).toContain("reply 30.2"));
    await user.keyboard("gg");
    await waitFor(() => expect(cursorText()).toContain("Turn 1"));
    await user.keyboard("j");
    await waitFor(() => expect(cursorText()).toContain("prompt 1"));
    // 6 rows per turn: header, prompt, tool call, three replies.
    await user.keyboard("12j");
    await waitFor(() => expect(cursorText()).toContain("prompt 3"));
    await user.keyboard("G");
    await waitFor(() => expect(cursorText()).toContain("reply 30.3"));
    expect(drawn()).toBeLessThan(60);
  });

  it("returns from the prompt to the latest item even when it is offscreen", async () => {
    await openConversation(conversation(30));
    await waitFor(() => expect(cursorText()).toContain("reply 30.3"));
    const user = userEvent.setup();
    await user.keyboard("gg");
    await waitFor(() => expect(cursorText()).toContain("Turn 1"));
    await user.keyboard("12j");
    await waitFor(() => expect(cursorText()).toContain("Turn 3"));
    await waitFor(() => expect(screen.queryByText("reply 30.3")).toBeNull());
    await user.keyboard("i{Escape}{Escape}");
    await waitFor(() => expect(cursorText()).toContain("reply 30.3"));
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });

  it("goes to a turn with 12G, 12gg and :12, counted from 1", async () => {
    await openConversation(conversation(30));
    await waitFor(() => expect(cursorText()).toContain("reply 30.3"));
    const user = userEvent.setup();
    await user.keyboard("12G");
    await waitFor(() => expect(cursorText()).toContain("Turn 12"));
    await user.keyboard("3gg");
    await waitFor(() => expect(cursorText()).toContain("Turn 3"));
    await user.keyboard(":20{Enter}");
    await waitFor(() => expect(cursorText()).toContain("Turn 20"));
    await user.keyboard(":99{Enter}");
    await waitFor(() => expect(screen.getByTestId("key-message").textContent).toBe("No turn 99"));
  });

  it("goes to the next and previous turn with ]] and [[", async () => {
    await openConversation(conversation(30));
    await waitFor(() => expect(cursorText()).toContain("reply 30.3"));
    const user = userEvent.setup();
    await user.keyboard("[[[[");
    await waitFor(() => expect(cursorText()).toContain("Turn 30"));
    await user.keyboard("2[[[[");
    await waitFor(() => expect(cursorText()).toContain("Turn 28"));
    await user.keyboard("]]");
    await waitFor(() => expect(cursorText()).toContain("Turn 29"));
    await user.keyboard("j[[[[");
    await waitFor(() => expect(cursorText()).toContain("Turn 29"));
  });
});

describe("the row's own keys", () => {
  it("opens and closes a tool call with Enter, za, zo, zc, zR and zM", async () => {
    await openConversation(conversation(2));
    await waitFor(() => expect(cursorText()).toContain("reply 2.3"));
    const user = userEvent.setup();
    await user.keyboard("3k");
    await waitFor(() => expect(cursorText()).toContain("A execute call"));
    const row = document.activeElement as HTMLElement;
    const button = () => row.querySelector("button[aria-expanded]") as HTMLElement;
    expect(button().getAttribute("aria-expanded")).toBe("false");
    await user.keyboard("{Enter}");
    expect(button().getAttribute("aria-expanded")).toBe("true");
    expect(row.textContent).toContain("built 2");
    await user.keyboard("za");
    expect(button().getAttribute("aria-expanded")).toBe("false");
    await user.keyboard("zo");
    expect(button().getAttribute("aria-expanded")).toBe("true");
    await user.keyboard("zc");
    expect(button().getAttribute("aria-expanded")).toBe("false");
    await user.keyboard("zR");
    await waitFor(() =>
      expect(
        Array.from(document.querySelectorAll('[data-tool-call] button[aria-expanded="true"]')),
      ).toHaveLength(2),
    );
    await user.keyboard("zM");
    expect(document.querySelectorAll('[data-tool-call] button[aria-expanded="true"]')).toHaveLength(
      0,
    );
    // The cursor stayed on the row.
    expect(document.activeElement).toBe(row);
  });

  it("copies the item with yy: the message as written, the command and its output", async () => {
    await openConversation(conversation(2));
    await waitFor(() => expect(cursorText()).toContain("reply 2.3"));
    const user = userEvent.setup();
    await user.keyboard("yy");
    await waitFor(() => expect(screen.getByTestId("key-message").textContent).toBe("Copied"));
    expect(await navigator.clipboard.readText()).toBe("reply 2.3");
    await user.keyboard("3kyy");
    await waitFor(async () =>
      expect(await navigator.clipboard.readText()).toBe("$ make t2\nbuilt 2"),
    );
  });

  it("asks for the row's turn's changes with gd, by running :diff with its number", async () => {
    const { services } = await openConversation(conversation(3));
    // The review feature's `:diff`, stood in for here.
    const asked: string[] = [];
    services.keys.register({
      map: DIFF,
      handlers: () => ({ commands: { diff: ({ args }) => void asked.push(args) } }),
      enabled: () => true,
    });
    await waitFor(() => expect(cursorText()).toContain("reply 3.3"));
    const user = userEvent.setup();
    await user.keyboard("gd");
    expect(asked).toEqual(["3"]);
    await user.keyboard("2G");
    await waitFor(() => expect(cursorText()).toContain("Turn 2"));
    await user.keyboard("jgd");
    expect(asked).toEqual(["3", "2"]);
  });

  it("opens the row's link with gx, and offers hints with several", async () => {
    const c = conversation(1, 0);
    const t = c.turns[0] as Turn;
    c.items.push(agentText(t, "see [one](https://example.com/1)"));
    c.items.push(agentText(t, "[a](https://example.com/a) or [b](https://example.com/b)"));
    const { services } = await openConversation(c);
    await waitFor(() => expect(cursorText()).toContain("a or b"));
    const user = userEvent.setup();
    await user.keyboard("gx");
    await waitFor(() => expect(services.keys.ui.getSnapshot().hint?.targets).toHaveLength(2));
    await user.keyboard("{Escape}k");
    const opened: string[] = [];
    const link = document.activeElement?.querySelector("a") as HTMLAnchorElement;
    link.addEventListener("click", (e) => {
      e.preventDefault();
      opened.push(link.href);
    });
    await user.keyboard("gx");
    expect(opened).toEqual(["https://example.com/1"]);
  });

  it("says when there is nothing older to load", async () => {
    await openConversation(conversation(2));
    await waitFor(() => expect(cursorText()).toContain("reply 2.3"));
    const user = userEvent.setup();
    await user.keyboard("gO");
    await waitFor(() =>
      expect(screen.getByTestId("key-message").textContent).toBe("Nothing older to load"),
    );
    expect(cursorRow()).not.toBeNull();
  });
});

describe("the cursor while the conversation changes", () => {
  it("stays on its row, mounted, while the reply streams past it; G follows again", async () => {
    const c = conversation(5);
    const last = c.turns.length - 1;
    c.turns[last] = { ...(c.turns[last] as Turn), status: "running" };
    const s = await openConversation(c);
    await waitFor(() => expect(cursorText()).toContain("reply 5.3"));
    const user = userEvent.setup();
    await user.keyboard("4k");
    await waitFor(() => expect(cursorText()).toContain("prompt 5"));
    const row = document.activeElement as HTMLElement;
    const t = c.turns[last] as Turn;
    for (let i = 0; i < 30; i++) s.event("item.started", { item: agentText(t, `stream ${i}`) });
    await waitFor(() => expect(screen.getByText("stream 29")).toBeTruthy());
    // Followed the end, far past the cursor's row, which is still in the page and focused.
    expect(screen.queryByText("reply 5.1")).toBeNull();
    expect(row.isConnected).toBe(true);
    expect(document.activeElement).toBe(row);
    await user.keyboard("j");
    await waitFor(() => expect(cursorText()).toContain("A execute call"));
    await user.keyboard("G");
    await waitFor(() => expect(cursorText()).toContain("stream 29"));
    s.event("item.started", { item: agentText(t, "one more") });
    await waitFor(() => expect(screen.getByText("one more")).toBeTruthy());
  });

  it("stays on its row when older items load above it, and can then reach them", async () => {
    const recent = conversation(5, 3, 10);
    const older = conversation(10, 3, 0);
    await openConversation(recent, {
      hasOlder: true,
      handler: (req) =>
        req.method === "session/items"
          ? { has_older: false, items: older.items, requests: [], turns: older.turns }
          : {},
    });
    await waitFor(() => expect(cursorText()).toContain("reply 15.3"));
    const user = userEvent.setup();
    await user.keyboard("2k");
    const id = cursorRow();
    await user.keyboard("gO");
    await waitFor(() => expect(document.querySelector("[data-older]")).toBeNull());
    expect(cursorRow()).toBe(id);
    await user.keyboard("3G");
    await waitFor(() => expect(cursorText()).toContain("Turn 3"));
  });
});

describe("with the Vim keys off", () => {
  it("rows are no tab stops and nothing takes the focus", async () => {
    await openConversation(conversation(3), { keysOff: true });
    await screen.findByText("reply 3.3");
    await new Promise((r) => setTimeout(r, 50));
    expect(cursorRow()).toBeNull();
    expect(document.querySelector("[data-keys-row][tabindex]")).toBeNull();
    const user = userEvent.setup();
    await user.keyboard("G");
    expect(cursorRow()).toBeNull();
  });
});

// The session id is used by the helpers; a turn of it for builders in other tests.
void turn(SID, 0);
