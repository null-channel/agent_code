// The request cards: every recorded scenario with a request, options and request kinds this
// version does not know, declining, a request answered by another client, failures that
// keep what was typed, focus, and the waiting notice.

import { ERROR_CODES, type Request } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { rpcError } from "../../test/fake-server";
import { loadTranscript } from "../../test/fixtures";
import { renderApp, savedServer } from "../../test/render";
import { ScenarioServer } from "../../test/scenario-server";
import {
  openSession,
  permissionRequest,
  resetComposerState,
  runningTurn,
  SESSION_ID,
  TURN_ID,
  toolCall,
} from "./test-session";

beforeEach(resetComposerState);

function playScenario(scenario: string) {
  const server = new ScenarioServer(loadTranscript(scenario));
  window.location.hash = `#/s/${server.session.id}`;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return server;
}

/** The prompt of the recording's `turn/start`. */
function recordedPrompt(scenario: string): string {
  const r = loadTranscript(scenario).records.find(
    (x) => x.type === "message" && x.dir === "to_server" && x.message.method === "turn/start",
  );
  if (r?.type !== "message") throw new Error("no turn/start");
  return (r.message.params as { input: { text: string }[] }).input[0]?.text ?? "";
}

async function startRecordedTurn(scenario: string) {
  const user = userEvent.setup();
  await user.click(await screen.findByLabelText("Prompt"));
  await user.paste(recordedPrompt(scenario));
  await user.click(screen.getByRole("button", { name: "Send" }));
  return user;
}

function respondCalls(server: ScenarioServer) {
  return server.received.filter((r) => r.method === "request/respond").map((r) => r.params);
}

describe("recorded requests", () => {
  it("permission_allowed: shows the request and its tool call, and allows once", async () => {
    const server = playScenario("permission_allowed");
    const user = await startRecordedTurn("permission_allowed");
    const card = await screen.findByRole("region", { name: "Permission request" });
    expect(within(card).getByText("Run `rm -rf build`")).toBeTruthy();
    expect(within(card).getByText("Deletes the build directory.")).toBeTruthy();
    // The tool call it is about, rendered from its kind.
    const tool = within(card).getByTestId("request-tool");
    expect(tool.querySelector('[data-tool-kind="execute"]')).not.toBeNull();
    expect(within(card).getByText("rm -rf build")).toBeTruthy();
    // One button per offered option, styled by kind.
    const buttons = within(card)
      .getAllByRole("button")
      .filter((b) => b.hasAttribute("data-option-kind"));
    expect(buttons.map((b) => [b.textContent, b.dataset.optionKind])).toEqual([
      ["Allow once", "allow_once"],
      ["Always allow", "allow_always"],
      ["Deny", "deny"],
    ]);
    // Send became Interrupt and handed the focus to the prompt; the card that opened does
    // not take it out of the prompt (a key meant for the text must not answer it). It is
    // announced instead.
    expect(document.activeElement).toBe(screen.getByLabelText("Prompt"));
    await waitFor(() =>
      expect(screen.getByTestId("request-announcement").textContent).toContain(
        "Permission request waiting for your answer",
      ),
    );

    await user.click(within(card).getByRole("button", { name: "Allow once" }));
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: /Permission request/ })).toBeNull(),
    );
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);
    expect(respondCalls(server)[0]?.resolution).toEqual({ type: "option", option_id: "allow" });
  });

  it("permission_denied: denies without a note", async () => {
    const server = playScenario("permission_denied");
    const user = await startRecordedTurn("permission_denied");
    const card = await screen.findByRole("region", { name: "Permission request" });
    await user.click(within(card).getByRole("button", { name: "Deny" }));
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);
    expect(respondCalls(server)[0]?.resolution).toEqual({ type: "option", option_id: "deny" });
  });

  it("question: answers a choice and free text", async () => {
    const server = playScenario("question");
    const user = await startRecordedTurn("question");
    const card = await screen.findByRole("region", { name: "Question" });
    expect(within(card).getByText("Branch")).toBeTruthy();
    const main = within(card).getByRole("radio", { name: "main" });
    await user.click(main);
    // Typing "other" text replaces the single choice.
    await user.type(
      within(card).getByRole("textbox", { name: "Which branch should I use? (other)" }),
      "x",
    );
    expect((main as HTMLInputElement).checked).toBe(false);
    await user.clear(
      within(card).getByRole("textbox", { name: "Which branch should I use? (other)" }),
    );
    await user.click(within(card).getByRole("radio", { name: "dev" }));
    await user.type(
      within(card).getByRole("textbox", { name: "Anything else?" }),
      "Run the tests first",
    );
    await user.click(within(card).getByRole("button", { name: "Answer" }));
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);
  });

  it("two_clients: a request answered by another client updates in place", async () => {
    const server = playScenario("two_clients");
    await startRecordedTurn("two_clients");
    const card = await screen.findByRole("region", {
      name: "Permission request, no longer open",
    });
    expect(card.textContent).toContain("Answered in agentcode.web: Allow once.");
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);
    expect(respondCalls(server)).toEqual([]);
  });
});

describe("request cards", () => {
  async function withRequest(request: Request, handler?: (m: string, p: unknown) => unknown) {
    return openSession({
      turns: [runningTurn()],
      inFlight: [toolCall()],
      requests: [request],
      handler: (req) =>
        handler !== undefined ? handler(req.method, req.params) : { request: { id: "x" } },
    });
  }

  it("render options of unknown kinds as neutral buttons and answer with them", async () => {
    const s = await withRequest(
      permissionRequest({
        permission: {
          title: "Fetch https://example.com",
          options: [
            { id: "later", kind: "ask_me_later", label: "Ask me later" },
            { id: "allow", kind: "allow_session", label: "Allow for session" },
          ],
        },
      }),
    );
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Permission request" });
    // A kind this version does not know is named on the button, as it is.
    const later = within(card).getByRole("button", {
      name: /^Ask me later ?\(kind: ask_me_later\)$/,
    });
    expect(later.dataset.optionKind).toBe("ask_me_later");
    // A label that says what its known kind does gets nothing more.
    expect(within(card).getByRole("button", { name: "Allow for session" })).toBeTruthy();
    // No deny option: no note field.
    expect(within(card).queryByRole("button", { name: "Add a note for the agent" })).toBeNull();
    await user.click(later);
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]).toEqual(
      expect.objectContaining({
        session_id: "ses_0001",
        request_id: "req_0001",
        resolution: { type: "option", option_id: "later" },
      }),
    );
  });

  it("chooses a duration without falling back to a session for invalid input", async () => {
    const s = await withRequest(
      permissionRequest({
        permission: {
          title: "Read file — /tmp/example",
          options: [
            { id: "access.deny", kind: "deny", label: "Deny" },
            { id: "access.temporary", kind: "allow_session", label: "Grant temporarily" },
            { id: "access.project", kind: "allow_always", label: "Add to project" },
          ],
        },
      }),
    );
    const user = userEvent.setup();
    const card = within(await screen.findByRole("region", { name: "Permission request" }));
    const picker = card.getByRole("combobox", { name: "Temporary access" });
    const grant = card.getByRole("button", { name: "Grant temporarily" });
    expect((picker as HTMLSelectElement).value).toBe("session");
    await user.selectOptions(picker, "custom");
    await user.click(grant);
    expect(s.calls("request/respond")).toHaveLength(0);
    await user.type(card.getByRole("spinbutton", { name: "Minutes" }), "35");
    await user.click(grant);
    await waitFor(() =>
      expect(s.calls("request/respond")[0]?.resolution).toEqual({
        type: "option",
        option_id: "access.temporary",
        note: "minutes=35",
      }),
    );
  });

  it("send a note with a denial", async () => {
    const s = await withRequest(permissionRequest());
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Permission request" });
    await user.click(within(card).getByRole("button", { name: "Add a note for the agent" }));
    await user.type(within(card).getByRole("textbox"), "use cargo clean instead");
    await user.click(within(card).getByRole("button", { name: "Deny" }));
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({
      type: "option",
      option_id: "deny",
      note: "use cargo clean instead",
    });
  });

  it("decline when dismissed", async () => {
    const s = await withRequest(permissionRequest());
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Permission request" });
    await user.click(within(card).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({ type: "declined" });
  });

  it("show a request of an unknown kind neutrally, and decline it", async () => {
    const odd = {
      ...permissionRequest(),
      kind: "consent_form",
      consent: { pages: 3 },
    } as unknown as Request;
    delete (odd as unknown as Record<string, unknown>).permission;
    const s = await withRequest(odd);
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Request" });
    expect(card.textContent).toContain("cannot show");
    await user.click(within(card).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({ type: "declined" });
  });

  it("keeps an async question above the prompt during work and submits one reply", async () => {
    const user = userEvent.setup();
    const request: Request = {
      id: "req_async",
      turn_id: TURN_ID,
      session_id: SESSION_ID,
      created_at: "2026-01-01T00:00:00.000Z",
      kind: "question",
      liveness: "live_async",
      status: "open",
      question: {
        questions: [
          {
            id: "0",
            text: "Branch?",
            multi: false,
            secret: false,
            allow_other: true,
            options: [
              { id: "0", label: "main" },
              { id: "1", label: "release" },
            ],
          },
          { id: "1", text: "Notes?", multi: false, secret: false, allow_other: true },
        ],
      },
    };
    const s = await openSession({ turns: [runningTurn()], requests: [request] });
    const card = await screen.findByRole("region", { name: "Question" });
    expect(card.textContent).toContain("can keep working");
    expect(screen.getByTitle("Running")).toBeTruthy();
    expect(screen.getByTestId("waiting-marker")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Steer" })).toBeTruthy();
    const send = within(card).getByRole("button", { name: "Answer" });
    expect(send.hasAttribute("disabled")).toBe(true);
    await user.click(within(card).getByRole("radio", { name: "release" }));
    s.event("item.started", { item: toolCall() });
    await user.type(within(card).getByLabelText("Notes?"), "Tag it");
    await user.click(send);
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({
      type: "answers",
      answers: { "0": { option_ids: ["1"] }, "1": { option_ids: [], text: "Tag it" } },
    });
    expect(s.calls("turn/steer")).toEqual([]);
    s.event("request.resolved", { request: { ...request, status: "resolved" } });
    await waitFor(() => expect(screen.queryByRole("region", { name: "Question" })).toBeNull());
  });

  it("render multiple choice and secret questions", async () => {
    const question = {
      ...permissionRequest(),
      kind: "question",
      item_id: undefined,
      question: {
        questions: [
          {
            id: "langs",
            text: "Which languages?",
            multi: true,
            allow_other: false,
            secret: false,
            options: [
              { id: "rs", label: "Rust" },
              { id: "ts", label: "TypeScript", description: "The web client" },
            ],
          },
          { id: "key", text: "API key", multi: false, allow_other: false, secret: true },
        ],
      },
    } as unknown as Request;
    delete (question as unknown as Record<string, unknown>).permission;
    const s = await withRequest(question);
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Question" });
    await user.click(within(card).getByRole("checkbox", { name: /Rust/ }));
    await user.click(within(card).getByRole("checkbox", { name: /TypeScript/ }));
    const secret = card.querySelector<HTMLInputElement>('input[aria-label="API key"]');
    expect(secret?.type).toBe("password");
    await user.type(secret as HTMLInputElement, " s3cret ");
    await user.click(within(card).getByRole("button", { name: "Answer" }));
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    expect(s.calls("request/respond")[0]?.resolution).toEqual({
      type: "answers",
      answers: { langs: { option_ids: ["rs", "ts"] }, key: { option_ids: [], text: " s3cret " } },
    });
  });

  it("keep what was typed when answering fails, and show what the server said", async () => {
    let fail = true;
    const s = await withRequest(permissionRequest(), (method) => {
      if (method === "request/respond" && fail) {
        fail = false;
        throw rpcError(ERROR_CODES.invalid_state, "the request is not open");
      }
      return { request: { id: "x" } };
    });
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Permission request" });
    await user.click(within(card).getByRole("button", { name: "Add a note for the agent" }));
    await user.type(within(card).getByRole("textbox"), "no");
    await user.click(within(card).getByRole("button", { name: "Deny" }));
    expect((await within(card).findByRole("alert")).textContent).toBe("the request is not open");
    expect((within(card).getByRole("textbox") as HTMLInputElement).value).toBe("no");
    await user.click(within(card).getByRole("button", { name: "Deny" }));
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(2));
  });

  it("update in place when another client answers, until closed", async () => {
    const s = await withRequest(permissionRequest());
    const user = userEvent.setup();
    await screen.findByRole("region", { name: "Permission request" });
    s.event("request.resolved", {
      request: {
        ...permissionRequest(),
        status: "resolved",
        resolution: { type: "option", option_id: "always" },
        resolved_by: { client: "agentcode.nvim", kind: "editor" },
        resolved_at: "2026-01-01T00:00:09.000Z",
      },
    });
    const done = await screen.findByRole("region", { name: "Permission request, no longer open" });
    expect(done.textContent).toContain("Answered in agentcode.nvim: Always allow.");
    expect(within(done).queryByRole("button", { name: "Deny" })).toBeNull();
    await user.click(within(done).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("region", { name: /Permission request/ })).toBeNull();
  });

  it("say when a request expired", async () => {
    const s = await withRequest(permissionRequest());
    await screen.findByRole("region", { name: "Permission request" });
    s.event("request.resolved", {
      request: { ...permissionRequest(), status: "expired" },
    });
    const done = await screen.findByRole("region", { name: "Permission request, no longer open" });
    expect(done.textContent).toContain("No longer waiting");
  });

  it("cannot be answered from a connection that can only read", async () => {
    await openSession({
      scopes: ["read"],
      turns: [runningTurn()],
      requests: [permissionRequest()],
    });
    const card = await screen.findByRole("region", { name: "Permission request" });
    expect(within(card).getByRole("button", { name: "Allow once" })).toHaveProperty(
      "disabled",
      true,
    );
    expect(within(card).getByText("This connection can only read.")).toBeTruthy();
  });

  it("show a waiting notice that leads to the card, and focus the card when it is asked for", async () => {
    const s = await openSession({ turns: [runningTurn()], inFlight: [toolCall()] });
    const user = userEvent.setup();
    const box = await screen.findByLabelText("Prompt");
    await user.click(box);
    expect(screen.queryByTestId("waiting-indicator")).toBeNull();
    s.event("request.opened", { request: permissionRequest({ turn_id: TURN_ID }) });
    let card = await screen.findByRole("region", { name: "Permission request" });
    // Typing in the prompt: the card does not take the focus, it is announced.
    await waitFor(() =>
      expect(screen.getByTestId("request-announcement").textContent).toContain(
        "waiting for your answer",
      ),
    );
    expect(document.activeElement).toBe(box);
    // The card is on screen: no notice on top of it.
    expect(screen.queryByTestId("waiting-indicator")).toBeNull();

    // On another tab of the session, the notice says so, and leads back to the card.
    await user.click(screen.getByRole("tab", { name: "Changes" }));
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Permission request" })).toBeNull(),
    );
    const notice = await screen.findByTestId("waiting-indicator");
    expect(notice.textContent).toContain("waiting for your answer");
    // It sits at the top of the window, clear of the prompt box at the bottom.
    expect(notice.parentElement?.className).toContain("top-2");
    expect(notice.parentElement?.className).not.toContain("bottom");

    await user.click(within(notice).getByRole("button", { name: "Show me" }));
    card = await screen.findByRole("region", { name: "Permission request" });
    await waitFor(() => expect(document.activeElement).toBe(card));
    await waitFor(() => expect(screen.queryByTestId("waiting-indicator")).toBeNull());

    await user.click(within(card).getByRole("button", { name: "Allow once" }));
    s.event("request.resolved", {
      request: {
        ...permissionRequest(),
        status: "resolved",
        resolution: { type: "option", option_id: "allow" },
      },
    });
    await waitFor(() => expect(screen.queryByTestId("waiting-indicator")).toBeNull());
  });
});
