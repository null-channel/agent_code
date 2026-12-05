// The request keys through the whole app (docs/keyboard.md 3.4 and section 4): each answer
// by the option's kind, the half-second guard (the clock is faked), the window's focus, a
// request never taking the cursor or the caret, `r` into the card and out, `gr`, `:respond`,
// and the keys being off.

import type { Request } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { boxText } from "../../common/editor/testing";
import {
  openSession,
  permissionRequest,
  resetComposerState,
  runningTurn,
  TURN_ID,
  toolCall,
} from "./test-session";

beforeEach(() => {
  resetComposerState();
  vi.useFakeTimers({ toFake: ["Date"] });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** Moves the faked clock on, past the guard. */
function later(ms = 600) {
  vi.setSystemTime(Date.now() + ms);
}

const message = () => screen.getByTestId("key-message").textContent;

/** A session whose turn runs, with a request that opens after the app is shown. */
async function withRequest(request: Request = permissionRequest()) {
  const s = await openSession({
    turns: [runningTurn()],
    inFlight: [toolCall()],
    handler: (req) => (req.method === "request/respond" ? {} : {}),
  });
  await screen.findByTestId("bottom-line");
  const before = document.activeElement;
  s.event("request.opened", { request });
  const card = await screen.findByRole("region", { name: /Permission request|Question/ });
  return { s, card, before };
}

describe("the answer keys", () => {
  it.each([
    ["a", "allow"],
    ["A", "always"],
    ["d", "deny"],
  ])("%s chooses the option of its kind, once the request has been on screen", async (key, id) => {
    const { s } = await withRequest();
    const user = userEvent.setup();
    later();
    await user.keyboard(key);
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({ type: "option", option_id: id });
  });

  it("is not bound when the request offers no such answer", async () => {
    const { s } = await withRequest();
    const user = userEvent.setup();
    later();
    await user.keyboard("sD");
    expect(s.calls("request/respond")).toHaveLength(0);
  });

  it("answers by the kind, whatever the label says", async () => {
    const tricky = permissionRequest({
      permission: {
        title: "Run it",
        options: [
          { id: "yes", kind: "deny", label: "Allow once" },
          { id: "no", kind: "allow_once", label: "Deny" },
        ],
      },
    });
    const { s } = await withRequest(tricky);
    const user = userEvent.setup();
    later();
    await user.keyboard("a");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({ type: "option", option_id: "no" });
  });

  it("dismisses with x", async () => {
    const { s } = await withRequest();
    const user = userEvent.setup();
    later();
    await user.keyboard("x");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({ type: "declined" });
  });

  it("holds back a key pressed within half a second of the request appearing", async () => {
    const { s } = await withRequest();
    const user = userEvent.setup();
    later(300);
    await user.keyboard("a");
    expect(message()).toBe("Not answered: the request has only just appeared");
    expect(s.calls("request/respond")).toHaveLength(0);
    later(300);
    await user.keyboard("a");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
  });

  it("answers nothing while the window does not have the focus", async () => {
    const { s } = await withRequest();
    const user = userEvent.setup();
    later();
    const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    await user.keyboard("a");
    expect(s.calls("request/respond")).toHaveLength(0);
    focus.mockReturnValue(true);
    await user.keyboard("a");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
  });

  it("answers the request under the cursor, else the one waiting longest", async () => {
    const s = await openSession({ turns: [runningTurn()], inFlight: [toolCall()] });
    await screen.findByTestId("bottom-line");
    s.event("request.opened", { request: permissionRequest() });
    s.event("request.opened", {
      request: permissionRequest({
        id: "req_0002",
        item_id: "itm_none",
        created_at: "2026-01-01T00:00:05.000Z",
        permission: { title: "Second", options: [{ id: "ok2", kind: "allow_once", label: "OK" }] },
      }),
    });
    await waitFor(() =>
      expect(screen.getAllByRole("region", { name: "Permission request" })).toHaveLength(2),
    );
    later();
    const user = userEvent.setup();
    const second = screen.getAllByRole("region", { name: "Permission request" })[1] as HTMLElement;
    second.focus();
    await user.keyboard("a");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.request_id).toBe("req_0002");
    // From elsewhere: the oldest.
    screen.getByRole("button", { name: "Interrupt" }).focus();
    await user.keyboard("a");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(2));
    expect(s.calls("request/respond")[1]?.request_id).toBe("req_0001");
  });
});

describe("a request appearing", () => {
  it("does not take the cursor, and the bottom line says a request is waiting", async () => {
    const s = await openSession({ turns: [runningTurn()], inFlight: [toolCall()] });
    await screen.findByTestId("bottom-line");
    const interrupt = screen.getByRole("button", { name: "Interrupt" });
    interrupt.focus();
    s.event("request.opened", { request: permissionRequest({ turn_id: TURN_ID }) });
    await screen.findByRole("region", { name: "Permission request" });
    await waitFor(() =>
      expect(screen.getByTestId("slot-waiting").textContent).toBe("A request is waiting"),
    );
    expect(document.activeElement).toBe(interrupt);
    // The slot names no keys.
    expect(screen.getByTestId("bottom-line-slot").textContent).not.toMatch(/\bgr\b|press/i);
  });

  it("does not take the caret from the prompt", async () => {
    const s = await openSession({ turns: [runningTurn()], inFlight: [toolCall()] });
    const box = (await screen.findByLabelText("Prompt")) as HTMLElement;
    const user = userEvent.setup();
    box.focus();
    await user.keyboard("half");
    s.event("request.opened", { request: permissionRequest() });
    await screen.findByRole("region", { name: "Permission request" });
    await user.keyboard(" a sentence");
    expect(boxText(box)).toBe("half a sentence");
    expect(document.activeElement).toBe(box);
  });
});

describe("into the card", () => {
  it("r goes to its first option, j and k move, Enter chooses", async () => {
    const { s, card } = await withRequest();
    const user = userEvent.setup();
    const from = screen.getByRole("button", { name: "Interrupt" });
    from.focus();
    await user.keyboard("r");
    expect(document.activeElement).toBe(within(card).getByRole("button", { name: /Allow once/ }));
    await user.keyboard("j");
    expect(document.activeElement).toBe(within(card).getByRole("button", { name: /Always allow/ }));
    await user.keyboard("k");
    expect(document.activeElement).toBe(within(card).getByRole("button", { name: /Allow once/ }));
    // Esc leaves for where the cursor was.
    await user.keyboard("{Escape}");
    expect(document.activeElement).toBe(from);
    await user.keyboard("r2j{Enter}");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({
      type: "option",
      option_id: "deny",
    });
  });

  it("i types a note; Esc goes back to the card, and d denies with it", async () => {
    const { s, card } = await withRequest();
    const user = userEvent.setup();
    await user.keyboard("ri");
    const note = within(card).getByLabelText(/Note for the agent/) as HTMLInputElement;
    await waitFor(() => expect(document.activeElement).toBe(note));
    await user.keyboard("not now");
    await user.keyboard("{Escape}");
    expect(document.activeElement).toBe(card);
    later();
    await user.keyboard("d");
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({
      type: "option",
      option_id: "deny",
      note: "not now",
    });
  });

  it("Enter on a question's choice chooses it without sending", async () => {
    const question = {
      id: "req_q",
      session_id: "ses_0001",
      turn_id: TURN_ID,
      kind: "question",
      liveness: "live",
      status: "open",
      created_at: "2026-01-01T00:00:00.000Z",
      question: {
        questions: [
          {
            id: "q1",
            text: "Which one?",
            options: [
              { id: "o1", label: "One" },
              { id: "o2", label: "Two" },
            ],
          },
        ],
      },
    } as unknown as Request;
    const { s, card } = await withRequest(question);
    const user = userEvent.setup();
    await user.keyboard("r");
    await user.keyboard("j{Enter}");
    expect((within(card).getByRole("radio", { name: "Two" }) as HTMLInputElement).checked).toBe(
      true,
    );
    expect(s.calls("request/respond")).toHaveLength(0);
  });

  it(":respond goes into the open request", async () => {
    const { card } = await withRequest();
    const user = userEvent.setup();
    await user.keyboard(":respond{Enter}");
    expect(document.activeElement).toBe(within(card).getByRole("button", { name: /Allow once/ }));
  });
});

describe("gr", () => {
  it("goes to the request waiting in this session", async () => {
    const { card } = await withRequest();
    const user = userEvent.setup();
    screen.getByRole("button", { name: "Interrupt" }).focus();
    await user.keyboard("gr");
    await waitFor(() => expect(document.activeElement).toBe(card));
    // On the card, `a` answers it (after the guard).
  });

  it("says when no request is waiting", async () => {
    await openSession({ turns: [runningTurn()] });
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard("gr");
    expect(message()).toBe("No request is waiting");
  });
});

describe("with the Vim keys off", () => {
  it("binds no answer key", async () => {
    const s = await openSession({
      turns: [runningTurn()],
      inFlight: [toolCall()],
      keysOff: true,
    });
    s.event("request.opened", { request: permissionRequest() });
    await screen.findByRole("region", { name: "Permission request" });
    later();
    const user = userEvent.setup();
    screen.getByRole("button", { name: "Interrupt" }).focus();
    await user.keyboard("a");
    expect(s.calls("request/respond")).toHaveLength(0);
    expect(screen.queryByTestId("bottom-line")).toBeNull();
  });
});
