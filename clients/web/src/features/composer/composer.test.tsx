// The composer in the whole app: the content blocks it sends (text, images, mentions,
// commands), starting versus steering, interrupting, the Enter setting, history, drafts
// across navigation, and a failed send that keeps everything.

import { ERROR_CODES, type Item } from "@agentcode/protocol";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { boxPlaceholder, boxText, setBoxCaret } from "../../common/editor/testing";
import { PROMPT_BUDGET } from "../../common/prompt/blocks";
import { rpcError } from "../../test/fake-server";
import { loadTranscript } from "../../test/fixtures";
import { renderApp, savedServer } from "../../test/render";
import { ScenarioServer } from "../../test/scenario-server";
import { BARE_CAPS, CAPS, openSession, resetComposerState, runningTurn } from "./test-session";

beforeEach(resetComposerState);

const prompt = () => screen.findByLabelText<HTMLElement>("Prompt");

function message(text: string): Item {
  return {
    id: "itm_1",
    turn_id: runningTurn().id,
    created_at: runningTurn().started_at,
    status: "completed",
    kind: "user_message",
    content: [{ type: "text", text }],
  };
}

function pngFile(name = "dot.png"): File {
  // The 1x1 PNG of the recorded `image` scenario.
  const b64 =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
  const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
  return new File([bytes], name, { type: "image/png" });
}

describe("the composer", () => {
  it("starts a turn with the text as typed, and keeps it in the history", async () => {
    const s = await openSession({ handler: () => ({ turn_id: "trn_0001" }) });
    const user = userEvent.setup();
    const box = await prompt();
    await user.click(box);
    await user.keyboard("Hello there{Shift>}{Enter}{/Shift}second line");
    expect(boxText(box)).toBe("Hello there\nsecond line");
    await user.keyboard("{Enter}");

    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    expect(s.calls("turn/start")[0]).toEqual(
      expect.objectContaining({
        session_id: "ses_0001",
        input: [{ type: "text", text: "Hello there\nsecond line" }],
      }),
    );
    await waitFor(() => expect(boxText(box)).toBe(""));
    // Up in an empty prompt brings the last prompt back; down returns to the empty one.
    await user.keyboard("{ArrowUp}");
    expect(boxText(box)).toBe("Hello there\nsecond line");
    setBoxCaret(box, boxText(box).length);
    await user.keyboard("{ArrowDown}");
    expect(boxText(box)).toBe("");
  });

  it("has no setting for what Enter does: Enter sends, Shift+Enter adds a line", async () => {
    // An earlier version kept a choice here; one left behind in this browser changes nothing.
    window.localStorage.setItem("agentcode.web.composer.enter.v1", "newline");
    const s = await openSession({ handler: () => ({ turn_id: "trn_0001" }) });
    const user = userEvent.setup();
    const box = await prompt();
    expect(screen.queryByRole("checkbox")).toBeNull();
    // And no line of help about the keys either.
    expect(screen.queryByText(/Enter sends/)).toBeNull();
    expect(screen.queryByText(/Shift\+Enter/)).toBeNull();
    await user.click(box);
    await user.keyboard("one{Shift>}{Enter}{/Shift}two");
    expect(boxText(box)).toBe("one\ntwo");
    expect(s.calls("turn/start")).toHaveLength(0);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    expect(s.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "one\ntwo" }]);
  });

  it("sends an image picked from a file as the recording does", async () => {
    const server = new ScenarioServer(loadTranscript("image"));
    window.location.hash = `#/s/${server.session.id}`;
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    const box = await prompt();
    await user.upload(screen.getByTestId("image-picker"), pngFile());
    const list = await screen.findByRole("list", { name: "Attachments" });
    expect(within(list).getByText("dot.png")).toBeTruthy();
    expect(list.querySelector("img")?.getAttribute("src")).toMatch(/^data:image\/png;base64,/);
    await user.click(box);
    await user.paste("script: plain\nWhat is in this picture?");
    await user.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => expect(server.received.some((r) => r.method === "turn/start")).toBe(true));
    // The scenario server compared the params (text, then the image) with the recording.
    expect(server.errors).toEqual([]);
    await waitFor(() => expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull());
  });

  it("refuses an image over the message limit and files that are not images", async () => {
    await openSession();
    const user = userEvent.setup({ applyAccept: false });
    const big = pngFile("huge.png");
    Object.defineProperty(big, "size", { value: PROMPT_BUDGET + 1 });
    const text = new File(["hi"], "notes.txt", { type: "text/plain" });
    await user.upload(screen.getByTestId("image-picker"), [big, text]);
    const status = await screen.findByText(/huge\.png .* would make the prompt larger/);
    expect(status).toBeTruthy();
    expect(screen.getByText(/notes\.txt is not a PNG, JPEG, GIF or WebP image/)).toBeTruthy();
    expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull();
  });

  it("attaches a pasted screenshot, and can remove it before sending", async () => {
    await openSession();
    const box = await prompt();
    fireEvent.paste(box, {
      clipboardData: { files: [pngFile("")], getData: () => "" },
    });
    const list = await screen.findByRole("list", { name: "Attachments" });
    expect(within(list).getByText("The pasted image")).toBeTruthy();
    await userEvent.setup().click(within(list).getByRole("button", { name: /Remove/ }));
    expect(screen.queryByRole("list", { name: "Attachments" })).toBeNull();
  });

  it("offers no image button when the agent does not take images", async () => {
    await openSession({ caps: BARE_CAPS });
    await prompt();
    expect(screen.queryByRole("button", { name: "Attach images" })).toBeNull();
    expect(screen.getByRole("button", { name: "Send" })).toBeTruthy();
  });

  it("completes @ mentions with fs/search and sends them as file references", async () => {
    const s = await openSession({
      handler: (req) => {
        if (req.method === "fs/search") {
          return { matches: [{ path: "src/main.rs" }, { path: "src/lib.rs" }], truncated: false };
        }
        return { turn_id: "trn_0001" };
      },
    });
    const user = userEvent.setup();
    const box = await prompt();
    await user.click(box);
    await user.keyboard("Look at @mai");
    const list = await screen.findByRole("listbox", { name: "Files" });
    expect(s.calls("fs/search").at(-1)).toEqual({
      kind: "files",
      query: "mai",
      session_id: "ses_0001",
      limit: 20,
    });
    expect(
      within(list)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["@src/main.rs", "@src/lib.rs"]);
    await user.keyboard("{Enter}");
    expect(boxText(box)).toBe("Look at @src/main.rs ");
    expect(screen.queryByRole("listbox")).toBeNull();
    const attachments = screen.getByRole("list", { name: "Attachments" });
    expect(within(attachments).getByText("src/main.rs")).toBeTruthy();
    await user.keyboard("please{Enter}");

    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    expect(s.calls("turn/start")[0]?.input).toEqual([
      { type: "text", text: "Look at @src/main.rs please" },
      { type: "file", path: "src/main.rs" },
    ]);
  });

  it("drops a mention whose @path was deleted from the text", async () => {
    const s = await openSession({
      handler: (req) =>
        req.method === "fs/search"
          ? { matches: [{ path: "a.txt" }], truncated: false }
          : { turn_id: "trn_0001" },
    });
    const user = userEvent.setup();
    const box = await prompt();
    await user.click(box);
    await user.keyboard("@a");
    await screen.findByRole("option", { name: "@a.txt" });
    await user.keyboard("{Tab}");
    await user.click(screen.getByRole("button", { name: "Remove a.txt" }));
    expect(boxText(box)).toBe("");
    await user.click(box);
    await user.keyboard("just text{Enter}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    expect(s.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "just text" }]);
  });

  it("completes the slash commands the agent advertises, only at the start", async () => {
    const s = await openSession({ handler: () => ({ turn_id: "trn_0001" }) });
    const user = userEvent.setup();
    const box = await prompt();
    await user.click(box);
    await user.keyboard("/co");
    const list = await screen.findByRole("listbox", { name: "Commands" });
    expect(within(list).getByText("/compact")).toBeTruthy();
    expect(within(list).getByText("Pretend to compact the context.")).toBeTruthy();
    await user.keyboard("{Tab}");
    expect(boxText(box)).toBe("/compact ");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    // Passed on as text, unchanged.
    expect(s.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "/compact" }]);
    // Not in the middle of a prompt.
    await user.keyboard("see /co");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("offers no command completion when the agent advertises none", async () => {
    await openSession({ caps: BARE_CAPS });
    const user = userEvent.setup();
    await user.click(await prompt());
    await user.keyboard("/co");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("steers a running turn where the agent can be steered, and says so", async () => {
    const s = await openSession({
      turns: [runningTurn()],
      handler: () => ({ turn_id: "trn_0001" }),
    });
    const user = userEvent.setup();
    expect(await screen.findByRole("button", { name: "Interrupt" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    // The box itself says what sending does now; no line under it does.
    expect(boxPlaceholder(await prompt())).toBe("Add to the running turn");
    await user.click(await prompt());
    await user.keyboard("also update the docs");
    await user.click(screen.getByRole("button", { name: "Steer" }));
    await waitFor(() => expect(s.calls("turn/steer")).toHaveLength(1));
    expect(s.calls("turn/steer")[0]).toEqual(
      expect.objectContaining({
        session_id: "ses_0001",
        input: [{ type: "text", text: "also update the docs" }],
      }),
    );
    expect(s.calls("turn/start")).toHaveLength(0);
    expect(await screen.findByText("Added to the running turn.")).toBeTruthy();
  });

  it("keeps the prompt while a turn runs when the agent cannot be steered", async () => {
    const s = await openSession({ caps: { ...CAPS, steer: false }, turns: [runningTurn()] });
    const user = userEvent.setup();
    await screen.findByRole("button", { name: "Interrupt" });
    expect(screen.queryByRole("button", { name: "Steer" })).toBeNull();
    const box = await prompt();
    await user.click(box);
    await user.keyboard("next step{Enter}");
    expect(boxText(box)).toBe("next step");
    expect(s.calls("turn/start")).toHaveLength(0);
    expect(s.calls("turn/steer")).toHaveLength(0);
    expect(screen.getByText(/Your prompt is kept/)).toBeTruthy();
    // When the turn ends, Send comes back.
    s.event("turn.completed", {
      turn: { ...runningTurn(), status: "completed", stop_reason: "end_turn", completed_at: "x" },
    });
    expect(await screen.findByRole("button", { name: "Send" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Interrupt" })).toBeNull();
  });

  it("interrupts the running turn, and shows a failure where it happened", async () => {
    let fail = true;
    const s = await openSession({
      turns: [runningTurn()],
      handler: (req) => {
        if (req.method === "turn/interrupt" && fail) {
          fail = false;
          throw rpcError(ERROR_CODES.driver_error, "the agent did not stop");
        }
        return { turn_id: "trn_0001" };
      },
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Interrupt" }));
    const alert = await within(screen.getByTestId("composer")).findByRole("alert");
    expect(alert.textContent).toBe("Not interrupted: the agent did not stop");
    await user.click(screen.getByRole("button", { name: "Interrupt" }));
    await waitFor(() => expect(s.calls("turn/interrupt")).toHaveLength(2));
    expect(s.calls("turn/interrupt")[1]).toEqual(
      expect.objectContaining({ session_id: "ses_0001" }),
    );
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });

  it("shows the prompt immediately, keeps the next draft and bridges a late event", async () => {
    const s = await openSession({ handler: () => undefined });
    const user = userEvent.setup();
    const box = await prompt();
    await user.click(box);
    await user.keyboard("first part{Enter}");
    const timeline = within(screen.getByTestId("timeline"));
    expect(boxText(box)).toBe("");
    expect(timeline.getByText("first part")).toBeTruthy();
    expect(timeline.getByText("Sending…")).toBeTruthy();
    expect(timeline.queryByText(/No turns yet/)).toBeNull();
    await user.keyboard("first part again{Enter}");
    expect(s.calls("turn/start")).toHaveLength(1);
    const id = s.server.requests("turn/start")[0]?.id;
    s.server.send({ jsonrpc: "2.0", id, result: { turn_id: "trn_0001" } });
    await timeline.findByText("Sent");
    expect(timeline.getByText("first part")).toBeTruthy();
    expect(boxText(box)).toBe("first part again");

    s.event("turn.started", { turn: runningTurn() });
    await timeline.findByText("Running");
    expect(timeline.getByText("first part")).toBeTruthy();
    s.event("item.started", { item: message("first part") });
    await timeline.findByText("Working…");
    expect(timeline.getAllByText("first part")).toHaveLength(1);
    expect(timeline.queryByText("Sent")).toBeNull();
    s.event("item.started", {
      item: { ...message(""), id: "itm_2", status: "in_progress", kind: "agent_message", text: "" },
    });
    await timeline.findByText("Writing…");
    expect(timeline.queryByText("Working…")).toBeNull();
  });

  it("shows work on an empty running turn without waiting for a message", async () => {
    await openSession({ turns: [runningTurn()] });
    expect(within(screen.getByTestId("timeline")).getByText("Working…")).toBeTruthy();
  });

  it("replaces an identical steer on the new event, even before the reply", async () => {
    const s = await openSession({
      keysOff: true,
      turns: [runningTurn()],
      items: [message("again")],
      handler: () => undefined,
    });
    const user = userEvent.setup();
    await user.type(await prompt(), "again{Enter}");
    const timeline = within(screen.getByTestId("timeline"));
    expect(timeline.getAllByText("again")).toHaveLength(2);
    s.event("item.started", { item: { ...message("again"), id: "itm_2" } });
    await timeline.findByText("Working…");
    expect(timeline.getAllByText("again")).toHaveLength(2);
    const id = s.server.requests("turn/steer")[0]?.id;
    s.server.send({ jsonrpc: "2.0", id, result: { turn_id: "trn_0001" } });
    await screen.findByText("Added to the running turn.");
    expect(timeline.getAllByText("again")).toHaveLength(2);
    s.event("turn.completed", { turn: { ...runningTurn(), status: "completed" } });
    await waitFor(() => expect(timeline.queryByText("Working…")).toBeNull());
  });

  it("restores a failed prompt alongside newer edits across navigation", async () => {
    const s = await openSession({ handler: () => undefined });
    const user = userEvent.setup();
    await user.click(await prompt());
    await user.keyboard("original{Enter}next");
    window.location.hash = "#/settings";
    await waitFor(() => expect(screen.queryByLabelText("Prompt")).toBeNull());
    window.location.hash = "#/s/ses_0001";
    const box = await prompt();
    expect(boxText(box)).toBe("next");
    expect(screen.getByRole("button", { name: "Sending…" })).toHaveProperty("disabled", true);
    const id = s.server.requests("turn/start")[0]?.id;
    s.server.send({ jsonrpc: "2.0", id, error: rpcError(ERROR_CODES.conflict, "busy") });
    await screen.findByText("Not sent: busy");
    expect(boxText(box)).toBe("original\nnext");
    expect(within(screen.getByTestId("timeline")).queryByText("original")).toBeNull();
  });

  it("keeps the text and the attachments when sending fails, with what the server said", async () => {
    const s = await openSession({
      handler: (req) => {
        if (req.method === "turn/start") {
          throw rpcError(ERROR_CODES.conflict, "a turn is already running");
        }
        return {};
      },
    });
    const user = userEvent.setup();
    await user.upload(screen.getByTestId("image-picker"), pngFile());
    await screen.findByRole("list", { name: "Attachments" });
    const box = await prompt();
    await user.click(box);
    await user.keyboard("describe it{Enter}");
    const alert = await within(screen.getByTestId("composer")).findByRole("alert");
    expect(alert.textContent).toBe("Not sent: a turn is already running");
    expect(boxText(box)).toBe("describe it");
    expect(
      within(screen.getByRole("list", { name: "Attachments" })).getByText("dot.png"),
    ).toBeTruthy();
    const input = s.calls("turn/start")[0]?.input as { type: string }[];
    expect(input.map((b) => b.type)).toEqual(["text", "image"]);
  });

  it("keeps a draft per session across navigation", async () => {
    await openSession();
    const user = userEvent.setup();
    await user.click(await prompt());
    await user.keyboard("half a thought");
    window.location.hash = "#/settings";
    await waitFor(() => expect(screen.queryByLabelText("Prompt")).toBeNull());
    window.location.hash = "#/s/ses_0001";
    const box = await prompt();
    expect(boxText(box)).toBe("half a thought");
  });

  it("hides the composer from a connection that can only read", async () => {
    await openSession({ scopes: ["read"] });
    expect(await screen.findByText("This connection can only read.")).toBeTruthy();
    expect(screen.queryByLabelText("Prompt")).toBeNull();
  });
});
