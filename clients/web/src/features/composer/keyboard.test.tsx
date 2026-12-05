// The composer and the request cards from the keyboard alone (docs/keyboard.md, round 0):
// the focus goes to the prompt when Send, Steer or Interrupt goes away, the completion list
// keeps its current entry in view, a request takes the focus only when nobody is typing, and
// what the option buttons and hints mean shows on focus.

import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { boxText } from "../../common/editor/testing";
import {
  CAPS,
  openSession,
  permissionRequest,
  resetComposerState,
  runningTurn,
  TURN_ID,
  toolCall,
} from "./test-session";

beforeEach(resetComposerState);

afterEach(() => {
  vi.restoreAllMocks();
});

/** Presses Tab until `el` has the focus. */
async function tabTo(user: ReturnType<typeof userEvent.setup>, el: HTMLElement): Promise<void> {
  for (let i = 0; i < 60 && document.activeElement !== el; i++) await user.tab();
  expect(document.activeElement).toBe(el);
}

async function prompt(): Promise<HTMLElement> {
  return (await screen.findByLabelText("Prompt")) as HTMLElement;
}

describe("the composer's buttons", () => {
  it("hands the focus to the prompt when Send becomes Interrupt, and back", async () => {
    const s = await openSession({ handler: () => ({ turn_id: TURN_ID }) });
    const user = userEvent.setup();
    const box = await prompt();
    box.focus();
    await user.keyboard("hello");
    screen.getByRole("button", { name: "Send" }).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    s.event("turn.started", { turn: runningTurn() });
    const interrupt = await screen.findByRole("button", { name: "Interrupt" });
    expect(document.activeElement).toBe(box);

    interrupt.focus();
    s.event("turn.completed", {
      turn: { ...runningTurn(), status: "completed", stop_reason: "end_turn", completed_at: "x" },
    });
    await screen.findByRole("button", { name: "Send" });
    expect(document.activeElement).toBe(box);
  });

  it("hands the focus to the prompt when the focused Send is disabled by its own request", async () => {
    // The answer to `turn/start` never comes, so Send stays disabled and is never replaced.
    const s = await openSession({ handler: () => new Promise(() => {}) });
    const user = userEvent.setup();
    const box = await prompt();
    box.focus();
    await user.keyboard("hello");
    const send = screen.getByRole("button", { name: "Send" }) as HTMLButtonElement;
    send.focus();
    fireEvent.click(send);
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    expect(send.disabled).toBe(true);
    // What a browser does with a focused control that becomes disabled: the focus falls to
    // the page. jsdom leaves it there until asked.
    if (document.activeElement === send) send.blur();
    await waitFor(() => expect(document.activeElement).toBe(box));
  });

  it("shows what Steer does on focus", async () => {
    await openSession({ turns: [runningTurn()] });
    const user = userEvent.setup();
    const box = await prompt();
    box.focus();
    await user.keyboard("more");
    const steer = screen.getByRole("button", { name: "Steer" });
    await tabTo(user, steer);
    const tip = document.getElementById(steer.getAttribute("aria-describedby") ?? "");
    expect(tip?.hidden).toBe(false);
    expect(tip?.textContent).toBe("Add this to the running turn");
    await user.tab();
    expect(tip?.hidden).toBe(true);
  });
});

describe("the completion list", () => {
  it("scrolls the current entry into view as the arrows move it", async () => {
    const scrolled: Element[] = [];
    // jsdom draws nothing and has no `scrollIntoView`: record the calls instead.
    const proto = Element.prototype;
    const had = Object.getOwnPropertyDescriptor(proto, "scrollIntoView");
    Object.defineProperty(proto, "scrollIntoView", {
      configurable: true,
      writable: true,
      value(this: Element) {
        scrolled.push(this);
      },
    });
    try {
      await openSession({
        caps: {
          ...CAPS,
          commands: [
            { name: "compact", description: "a" },
            { name: "commit", description: "b" },
            { name: "config", description: "c" },
          ],
        },
      });
      const user = userEvent.setup();
      (await prompt()).focus();
      await user.keyboard("/co");
      const list = await screen.findByRole("listbox", { name: "Commands" });
      const options = within(list).getAllByRole("option");
      expect(options.length).toBe(3);
      await user.keyboard("{ArrowDown}{ArrowDown}");
      expect(options[2]?.getAttribute("aria-selected")).toBe("true");
      expect(scrolled.at(-1)).toBe(options[2]);
      await user.keyboard("{ArrowUp}");
      expect(scrolled.at(-1)).toBe(options[1]);
    } finally {
      if (had !== undefined) Object.defineProperty(proto, "scrollIntoView", had);
      else Reflect.deleteProperty(proto, "scrollIntoView");
    }
  });
});

describe("Escape in the completion list", () => {
  it.each([
    ["the text box (Vim keys off)", true],
    ["the editor", false],
  ])(
    "is marked handled when it closes the list, also one with only a note: %s",
    async (_, keysOff) => {
      await openSession({
        caps: { ...CAPS, commands: [{ name: "compact", description: "a" }] },
        keysOff,
      });
      const user = userEvent.setup();
      const box = await prompt();
      box.focus();
      // `preventDefault` tells a dialog or drawer around it not to close as well.
      await user.keyboard("/co");
      await screen.findByRole("listbox", { name: "Commands" });
      expect(fireEvent.keyDown(box, { key: "Escape" })).toBe(false);
      await waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
      await user.clear(box);
      // Elsewhere in the text: the list closed at the start stays closed there.
      await user.keyboard("see @");
      await screen.findByText("Type to search the project's files");
      expect(fireEvent.keyDown(box, { key: "Escape" })).toBe(false);
      await waitFor(() =>
        expect(screen.queryByText("Type to search the project's files")).toBeNull(),
      );
      // With nothing open, Escape is not the text box's: it is left to whatever is around. The
      // editor takes it: to its NORMAL mode.
      expect(fireEvent.keyDown(box, { key: "Escape" })).toBe(keysOff);
      if (!keysOff) expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL");
    },
  );
});

describe("a request that opens", () => {
  it("leaves the focus in the prompt while someone types, and is announced", async () => {
    const s = await openSession({ turns: [runningTurn()], inFlight: [toolCall()] });
    const user = userEvent.setup();
    const box = await prompt();
    box.focus();
    await user.keyboard("half a sentence");
    s.event("request.opened", { request: permissionRequest({ turn_id: TURN_ID }) });
    await screen.findByRole("region", { name: "Permission request" });
    await waitFor(() =>
      expect(screen.getByTestId("request-announcement").textContent).toBe(
        "Permission request waiting for your answer, above the prompt.",
      ),
    );
    expect(document.activeElement).toBe(box);
    // Typing goes on into the prompt, not into the card.
    await user.keyboard(" more");
    expect(boxText(box)).toBe("half a sentence more");
  });

  it("leaves the focus in the open drawer, and is announced", async () => {
    const s = await openSession({ turns: [runningTurn()], inFlight: [toolCall()] });
    const user = userEvent.setup();
    screen.getByRole("button", { name: "Open sidebar" }).focus();
    await user.keyboard("{Enter}");
    const panel = within(screen.getByTestId("sidebar-drawer")).getByRole("complementary");
    // The drawer's panel has the focus: no text field, but the person is busy in the drawer.
    expect(document.activeElement).toBe(panel);
    s.event("request.opened", { request: permissionRequest({ turn_id: TURN_ID }) });
    await screen.findByRole("region", { name: "Permission request" });
    await waitFor(() =>
      expect(screen.getByTestId("request-announcement").textContent).toBe(
        "Permission request waiting for your answer, above the prompt.",
      ),
    );
    expect(document.activeElement).toBe(panel);
  });

  // With the Vim keys on the focus is the cursor, which a request never takes (keys.test.tsx).
  it("takes the focus when the focus is not in a text field (Vim keys off)", async () => {
    const s = await openSession({ turns: [runningTurn()], inFlight: [toolCall()], keysOff: true });
    screen.getByRole("button", { name: "Interrupt" }).focus();
    s.event("request.opened", { request: permissionRequest({ turn_id: TURN_ID }) });
    const card = await screen.findByRole("region", { name: "Permission request" });
    await waitFor(() => expect(document.activeElement).toBe(card));
  });

  it("says what each option means on focus, and what Dismiss does", async () => {
    // The card takes the focus as the session opens: so with the Vim keys off.
    await openSession({ turns: [runningTurn()], requests: [permissionRequest()], keysOff: true });
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Permission request" });
    await waitFor(() => expect(document.activeElement).toBe(card));
    const always = within(card).getByRole("button", { name: /Always allow/ });
    await tabTo(user, always);
    const tip = document.getElementById(always.getAttribute("aria-describedby") ?? "");
    expect(tip?.hidden).toBe(false);
    expect(tip?.textContent).toBe("From now on, saved as a rule");
    const dismiss = within(card).getByRole("button", { name: "Dismiss" });
    await tabTo(user, dismiss);
    expect(tip?.hidden).toBe(true);
    const hint = document.getElementById(dismiss.getAttribute("aria-describedby") ?? "");
    expect(hint?.hidden).toBe(false);
    expect(hint?.textContent).toBe("Decline without answering");
    await user.tab({ shift: true });
    expect(hint?.hidden).toBe(true);
  });
});
