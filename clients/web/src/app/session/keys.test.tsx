// The session route's keys and commands with the Vim keys on (docs/keyboard.md 3.1, 3.10 and
// 5): the usage strip in the bottom line's slot (and in place with the keys off), the tabs,
// stopping the turn, the config commands, and the session's own commands.

import type { Item, Turn } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  openSession,
  permissionRequest,
  resetComposerState,
  runningTurn,
  SESSION_ID,
} from "../../features/composer/test-session";

beforeEach(resetComposerState);
afterEach(() => vi.restoreAllMocks());

const message = () => screen.getByTestId("key-message").textContent;

function turnAt(index: number): Turn {
  return {
    id: `trn_${index}`,
    index,
    session_id: SESSION_ID,
    started_at: "2026-01-01T00:00:00.000Z",
    status: "completed",
    usage: {},
  } as Turn;
}

function reply(turn: Turn, text: string): Item {
  return {
    id: `itm_${turn.index}`,
    turn_id: turn.id,
    kind: "agent_message",
    status: "completed",
    created_at: "2026-01-01T00:00:01.000Z",
    text,
  } as Item;
}

/** A session with three finished turns, opened with the cursor on its last item. */
async function threeTurns(options: Parameters<typeof openSession>[0] = {}) {
  const turns = [turnAt(0), turnAt(1), turnAt(2)];
  const s = await openSession({
    turns,
    items: turns.map((t) => reply(t, `answer ${t.index + 1}`)),
    ...options,
  });
  await waitFor(() =>
    expect(document.activeElement?.closest("[data-keys-row]")?.textContent).toContain("answer 3"),
  );
  return s;
}

describe("the bottom line's slot", () => {
  it("holds the usage strip, which still hides and shows", async () => {
    await threeTurns();
    const slot = screen.getByTestId("bottom-line-slot");
    const strip = within(slot).getByTestId("session-usage");
    expect(within(strip).getByText("Tokens in / out")).toBeTruthy();
    expect(screen.getByTestId("session-view").contains(strip)).toBe(false);
    const user = userEvent.setup();
    await user.click(within(strip).getByRole("button", { name: "Usage" }));
    expect(within(slot).queryByText("Tokens in / out")).toBeNull();
    expect(within(slot).getByRole("button", { name: "Usage" })).toBeTruthy();
  });

  it("leaves the strip in place with the Vim keys off", async () => {
    await openSession({ keysOff: true });
    await screen.findByLabelText("Prompt");
    expect(screen.queryByTestId("bottom-line")).toBeNull();
    expect(screen.getByTestId("session-view").lastElementChild).toBe(
      screen.getByTestId("session-usage"),
    );
  });
});

describe("tabs", () => {
  it("gt and gT go to the next and previous tab, 2gt to the second", async () => {
    await threeTurns({ checkpoints: true });
    const user = userEvent.setup();
    const selected = () =>
      screen.getAllByRole("tab").find((t) => t.getAttribute("aria-selected") === "true")
        ?.textContent;
    expect(selected()).toBe("Conversation");
    await user.keyboard("gt");
    await waitFor(() => expect(selected()).toBe("Changes"));
    await user.keyboard("gt");
    await waitFor(() => expect(selected()).toBe("Usage"));
    await user.keyboard("gt");
    await waitFor(() => expect(selected()).toBe("Conversation"));
    await user.keyboard("gT");
    await waitFor(() => expect(selected()).toBe("Usage"));
    await user.keyboard("2gt");
    await waitFor(() => expect(selected()).toBe("Changes"));
  });

  it(":<number> on another tab goes to that turn in the conversation", async () => {
    await threeTurns({ checkpoints: true });
    const user = userEvent.setup();
    await user.keyboard("gt");
    await waitFor(() => expect(window.location.hash).toContain("/changes"));
    await user.keyboard(":2{Enter}");
    await waitFor(() =>
      expect(document.activeElement?.closest("[data-keys-row]")?.textContent).toContain("Turn 2"),
    );
    expect(window.location.hash).not.toContain("/changes");
  });
});

describe("from another tab", () => {
  it(":respond and gr go to the conversation and into the request", async () => {
    await threeTurns({ checkpoints: true, requests: [permissionRequest({ turn_id: "trn_2" })] });
    const user = userEvent.setup();
    await user.keyboard("gt");
    await waitFor(() => expect(window.location.hash).toContain("/changes"));
    await user.keyboard(":respond{Enter}");
    await waitFor(() => expect(document.activeElement?.textContent).toMatch(/^Allow once/));
    await user.keyboard("{Escape}gt");
    await waitFor(() => expect(window.location.hash).toContain("/changes"));
    await user.keyboard("gr");
    await waitFor(() =>
      expect(document.activeElement?.getAttribute("aria-label")).toBe("Permission request"),
    );
  });
});

describe("stopping the turn", () => {
  it("Ctrl-c and :stop interrupt the running turn", async () => {
    const s = await openSession({ turns: [runningTurn()], handler: () => ({}) });
    await screen.findByTestId("bottom-line");
    screen.getByRole("button", { name: "Interrupt" }).focus();
    const user = userEvent.setup();
    await user.keyboard("{Control>}c{/Control}");
    await waitFor(() => expect(s.calls("turn/interrupt")).toHaveLength(1));
    await user.keyboard(":stop{Enter}");
    await waitFor(() => expect(s.calls("turn/interrupt")).toHaveLength(2));
  });

  it("Ctrl-c copies instead while text is selected", async () => {
    const s = await openSession({ turns: [runningTurn()], handler: () => ({}) });
    await screen.findByTestId("bottom-line");
    screen.getByRole("button", { name: "Interrupt" }).focus();
    vi.spyOn(window, "getSelection").mockReturnValue({
      toString: () => "some text",
    } as unknown as Selection);
    const user = userEvent.setup();
    await user.keyboard("{Control>}c{/Control}");
    expect(s.calls("turn/interrupt")).toHaveLength(0);
  });

  it("says when no turn is running", async () => {
    await threeTurns();
    const user = userEvent.setup();
    await user.keyboard(":stop{Enter}");
    expect(message()).toBe("No turn is running");
  });
});

describe("config commands", () => {
  it(":model says the model, sets one, and completes the values", async () => {
    const s = await threeTurns({
      handler: (req) => (req.method === "session/set_config" ? { effect: "next_turn" } : {}),
    });
    const user = userEvent.setup();
    await user.keyboard(":model{Enter}");
    expect(message()).toBe("Model: Mock Small");
    await user.keyboard(":model mock-l{Tab}");
    expect((screen.getByRole("textbox", { name: /command/i }) as HTMLInputElement).value).toBe(
      "model mock-large ",
    );
    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(s.calls("session/set_config")[0]).toMatchObject({ key: "model", value: "mock-large" }),
    );
    await waitFor(() => expect(message()).toBe("Model: applies from the next turn"));
    await user.keyboard(":effort nope{Enter}");
    expect(message()).toBe("Not a value of Effort: nope");
    await user.keyboard(":config verbose on{Enter}");
    await waitFor(() =>
      expect(s.calls("session/set_config")[1]).toMatchObject({ key: "verbose", value: true }),
    );
  });

  it(":mode full_access asks first, Cancel first", async () => {
    const s = await threeTurns({ handler: () => ({ effect: "immediate" }) });
    const user = userEvent.setup();
    await user.keyboard(":mode full_access{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Give the agent full access?" });
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(s.calls("session/set_config")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Allow full access" }));
    await waitFor(() =>
      expect(s.calls("session/set_config")[0]).toMatchObject({
        key: "permission_mode",
        value: "full_access",
      }),
    );
  });
});

describe("the session's commands", () => {
  it(":rename with a title renames; without one opens the dialog", async () => {
    const s = await threeTurns({ handler: () => ({}) });
    const user = userEvent.setup();
    await user.keyboard(":rename New name{Enter}");
    await waitFor(() => expect(s.calls("session/update")[0]).toMatchObject({ title: "New name" }));
    await user.keyboard(":rename{Enter}");
    expect(await screen.findByRole("dialog", { name: "Rename session" })).toBeTruthy();
  });

  it(":archive archives, as the menu does", async () => {
    const s = await threeTurns({ handler: () => ({}) });
    const user = userEvent.setup();
    await user.keyboard(":archive{Enter}");
    await waitFor(() => expect(s.calls("session/update")[0]).toMatchObject({ archived: true }));
  });

  it(":fork forks at the turn people count from 1, and opens the new session", async () => {
    const s = await threeTurns({
      handler: (req) =>
        req.method === "session/fork" ? { session: { ...s.session, id: "ses_0002" } } : {},
    });
    const user = userEvent.setup();
    await user.keyboard(":fork 2{Enter}");
    await waitFor(() =>
      expect(s.calls("session/fork")[0]).toMatchObject({
        session_id: SESSION_ID,
        turn_id: "trn_1",
      }),
    );
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_0002"));
  });

  it(":delete asks first, with Cancel the default, then deletes", async () => {
    const s = await threeTurns({ handler: () => ({}) });
    const user = userEvent.setup();
    await user.keyboard(":delete{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Delete this session?" });
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(s.calls("session/delete")).toHaveLength(0);
    await user.keyboard(":delete{Enter}");
    const again = await screen.findByRole("dialog", { name: "Delete this session?" });
    await user.click(within(again).getByRole("button", { name: "Delete session" }));
    await waitFor(() => expect(s.calls("session/delete")).toHaveLength(1));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_0001"));
  });
});
