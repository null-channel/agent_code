// Opening a session and playing recorded scenarios through the placeholder features: the
// composer starts the turn, the timeline shows the items, the request card answers. The
// scenario server checks every call against the recording, params included.

import { formatUsage } from "@agentcode/client";
import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { buildRegistry } from "../../extensions/registry";
import { defineFeature } from "../../extensions/types";
import * as composer from "../../features/composer";
import { FakeServer, rpcError } from "../../test/fake-server";
import { loadTranscript, loadViews } from "../../test/fixtures";
import { renderApp, savedServer } from "../../test/render";
import { ScenarioServer } from "../../test/scenario-server";

function open(scenario: string) {
  const server = new ScenarioServer(loadTranscript(scenario));
  window.location.hash = `#/s/${server.session.id}`;
  const app = renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return { server, app };
}

/** The prompt the recording sent with `turn/start`. */
function recordedPrompt(scenario: string): string {
  const t = loadTranscript(scenario);
  const r = t.records.find(
    (x) => x.type === "message" && x.dir === "to_server" && x.message.method === "turn/start",
  );
  if (r?.type !== "message") throw new Error("no turn/start in the recording");
  const input = (r.message.params as { input: { text: string }[] }).input;
  return input[0]?.text ?? "";
}

async function sendPrompt(user: ReturnType<typeof userEvent.setup>, text: string) {
  const box = await screen.findByLabelText("Prompt");
  // user.type treats some characters as keys; paste the recorded text as it is.
  await user.click(box);
  await user.paste(text);
  await user.click(screen.getByRole("button", { name: "Send" }));
}

/** Where the usage strip keeps whether it is shown. */
const USAGE_KEY = "agentcode.web.session.usage.v1";

function finalAgentText(scenario: string): string {
  const view = loadViews(scenario)[0];
  const items = view?.final.turns.flatMap((t) => t.items) ?? [];
  const last = items.filter((i) => i.kind === "agent_message").at(-1);
  // Rendered as Markdown: inline code marks do not show as text.
  return (last?.text ?? "").replaceAll("`", "");
}

describe("a session", () => {
  it("renders a recorded plain reply through the placeholders, with the six numbers", async () => {
    const { server } = open("plain_reply");
    const user = userEvent.setup();

    const header = await screen.findByRole("heading", { level: 1, name: "Fixture" });
    expect(header).toBeTruthy();
    expect(screen.getByTestId("session-agent").textContent).toBe("Mock Agent");
    expect(screen.getByRole("link", { name: /Fixture/ }).getAttribute("aria-current")).toBe("page");

    await sendPrompt(user, recordedPrompt("plain_reply"));

    const timeline = screen.getByTestId("timeline");
    await waitFor(() => expect(timeline.textContent).toContain(finalAgentText("plain_reply")));
    expect(timeline.textContent).toContain("Hello there");
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);

    // The strip at the bottom shows the session's usage, formatted as every client formats it.
    const usage = loadViews("plain_reply")[0]?.final as unknown as { usage: object };
    const expected = formatUsage(usage.usage, 1);
    await waitFor(() =>
      expect(document.querySelector('[data-usage="tokens"]')?.textContent).toBe(expected.tokens),
    );
    for (const key of ["cost", "time", "turns", "changes", "context"] as const) {
      expect(document.querySelector(`[data-usage="${key}"]`)?.textContent).toBe(expected[key]);
    }
    expect(screen.getByText("Tokens in / out")).toBeTruthy();
    // No reply is pending, so the composer is ready again.
    expect(screen.queryByRole("button", { name: "Interrupt" })).toBeNull();
  });

  it("answers a permission request through the placeholder card", async () => {
    const { server } = open("permission_allowed");
    const user = userEvent.setup();
    await screen.findByRole("heading", { level: 1, name: "Permission" });
    await sendPrompt(user, recordedPrompt("permission_allowed"));

    const card = await screen.findByRole("region", { name: "Permission request" });
    expect(within(card).getByText("Run `rm -rf build`")).toBeTruthy();
    // The sidebar marks the session as waiting while it is open... (from the session feed)
    expect(within(card).getByRole("button", { name: "Deny" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Interrupt" })).toBeTruthy();
    await user.click(within(card).getByRole("button", { name: "Allow once" }));

    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Permission request" })).toBeNull(),
    );
    const timeline = screen.getByTestId("timeline");
    await waitFor(() =>
      expect(timeline.textContent).toContain(finalAgentText("permission_allowed")),
    );
    // The tool call renders from its kind.
    expect(timeline.querySelector('[data-tool-kind="execute"]')).not.toBeNull();
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);
    expect(server.received.find((r) => r.method === "request/respond")?.params).toEqual(
      expect.objectContaining({ resolution: { type: "option", option_id: "allow" } }),
    );
  });

  it("answers a question request with a choice and free text", async () => {
    const { server } = open("question");
    const user = userEvent.setup();
    await screen.findByRole("heading", { level: 1, name: "Question" });
    await sendPrompt(user, recordedPrompt("question"));

    const card = await screen.findByRole("region", { name: "Question" });
    await user.click(within(card).getByRole("radio", { name: "dev" }));
    await user.type(
      within(card).getByRole("textbox", { name: "Anything else?" }),
      "Run the tests first",
    );
    await user.click(within(card).getByRole("button", { name: "Answer" }));

    const timeline = screen.getByTestId("timeline");
    await waitFor(() => expect(timeline.textContent).toContain(finalAgentText("question")));
    await waitFor(() => expect(server.done).toBe(true));
    // The scenario server compared the answers with the recording.
    expect(server.errors).toEqual([]);
  });

  it("keeps the session through a dropped connection and shows the status meanwhile", async () => {
    const { server, app } = open("reconnect_replay");
    const user = userEvent.setup();
    await screen.findByRole("heading", { level: 1, name: "Reconnect" });
    const seen: string[] = [];
    const client = app.services.connection.getSnapshot();
    client?.status.subscribe(() => seen.push(client.status.getSnapshot().state));
    await sendPrompt(user, recordedPrompt("reconnect_replay"));

    const timeline = screen.getByTestId("timeline");
    await waitFor(
      () => expect(timeline.textContent).toContain(finalAgentText("reconnect_replay")),
      {
        timeout: 3000,
      },
    );
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);
    // The client resubscribed with its last seq, as the recording expects.
    const subscribes = server.received.filter((r) => r.method === "session/subscribe");
    expect(subscribes.at(-1)?.params).toEqual(expect.objectContaining({ after_seq: 5 }));
    expect(server.received.filter((r) => r.method === "initialize")).toHaveLength(2);
    // The status went through disconnected and back, on the same client.
    expect(seen).toEqual(["disconnected", "connecting", "connected"]);
    expect(app.services.connection.getSnapshot()).toBe(client);
  });

  it("says when a session cannot be opened", async () => {
    const server = new FakeServer();
    server.handler = (req) => {
      if (req.method === "session/subscribe") {
        throw rpcError(ERROR_CODES.not_found, "no session ses_missing");
      }
      if (req.method === "project/list") return { projects: [] };
      if (req.method === "agent/list") return { agents: [] };
      if (req.method === "session/list") return { items: [] };
      return {};
    };
    window.location.hash = "#/s/ses_missing";
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    expect(await screen.findByText("This session cannot be opened")).toBeTruthy();
    expect(screen.getByText("no session ses_missing")).toBeTruthy();
  });

  it("keeps the session usable when the timeline throws", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const server = new ScenarioServer(loadTranscript("plain_reply"));
    window.location.hash = `#/s/${server.session.id}`;
    const registry = buildRegistry({
      "../features/composer/index.ts": composer,
      "../features/timeline/index.ts": {
        feature: defineFeature({ id: "timeline", session: { timeline: BrokenTimeline } }),
      },
    });
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()], registry });

    expect(await screen.findByRole("heading", { level: 1, name: "Fixture" })).toBeTruthy();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The timeline failed.");
    // The composer beside it still starts the recorded turn.
    await sendPrompt(user, recordedPrompt("plain_reply"));
    await waitFor(() => expect(server.done).toBe(true));
    expect(server.errors).toEqual([]);
    error.mockRestore();
  });
});

describe("a session on a small screen", () => {
  function screenMatching(matching: (query: string) => boolean) {
    const original = window.matchMedia;
    window.matchMedia = ((query: string) => ({
      matches: matching(query),
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    })) as unknown as typeof window.matchMedia;
    return () => {
      window.matchMedia = original;
    };
  }

  it("keeps the usage numbers hidden at first on a short window", async () => {
    const restore = screenMatching((q) => q.includes("max-height"));
    try {
      open("plain_reply");
      await screen.findByRole("heading", { level: 1, name: "Fixture" });
      const usage = screen.getByTestId("session-usage");
      const toggle = within(usage).getByRole("button", { name: "Usage" });
      expect(toggle.getAttribute("aria-expanded")).toBe("false");
      expect(screen.queryByText("Tokens in / out")).toBeNull();
      // The conversation keeps a least height; the request cards give way first.
      const timeline = document.querySelector('[data-slot="timeline"]') as HTMLElement;
      expect(timeline.className).toMatch(/min-h-\[clamp\(/);
      // The prompt box is there, below the conversation.
      expect(await screen.findByLabelText("Prompt")).toBeTruthy();
    } finally {
      restore();
    }
  });

  it("shows the usage numbers at first on a large window", async () => {
    const restore = screenMatching(() => false);
    try {
      open("plain_reply");
      await screen.findByRole("heading", { level: 1, name: "Fixture" });
      const usage = screen.getByTestId("session-usage");
      const toggle = within(usage).getByRole("button", { name: "Usage" });
      expect(toggle.getAttribute("aria-expanded")).toBe("true");
      expect(within(usage).getByText("Tokens in / out")).toBeTruthy();
    } finally {
      restore();
    }
  });

  it("a choice made on a large window holds on a short one", async () => {
    window.localStorage.setItem(USAGE_KEY, "shown");
    const restore = screenMatching((q) => q.includes("max-height"));
    try {
      open("plain_reply");
      await screen.findByRole("heading", { level: 1, name: "Fixture" });
      expect(within(screen.getByTestId("session-usage")).getByText("Context")).toBeTruthy();
    } finally {
      restore();
    }
  });
});

describe("the usage strip", () => {
  it("sits under the prompt box, not in the header (Vim keys off)", async () => {
    // With the Vim keys on it sits in the bottom line instead (keys.test.tsx).
    window.localStorage.setItem("agentcode.web.keys.enabled", "off");
    open("plain_reply");
    const title = await screen.findByRole("heading", { level: 1, name: "Fixture" });
    const box = await screen.findByLabelText("Prompt");
    const usage = screen.getByTestId("session-usage");
    expect(title.closest("header")?.contains(usage)).toBe(false);
    expect(title.closest("header")?.textContent).not.toContain("Tokens in / out");
    // After the prompt box in the page, and the last thing in the session view.
    expect(box.compareDocumentPosition(usage) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByTestId("session-view").lastElementChild).toBe(usage);
  });

  it("hides and shows on its button, and the choice is kept", async () => {
    const first = open("plain_reply");
    const user = userEvent.setup();
    await screen.findByRole("heading", { level: 1, name: "Fixture" });
    const toggle = () =>
      within(screen.getByTestId("session-usage")).getByRole("button", { name: "Usage" });

    expect(screen.getByText("Tokens in / out")).toBeTruthy();
    // The button names the numbers it opens and closes.
    const numbers = document.getElementById(toggle().getAttribute("aria-controls") ?? "");
    expect(numbers?.querySelector('[data-usage="tokens"]')).toBeTruthy();

    await user.click(toggle());
    expect(toggle().getAttribute("aria-expanded")).toBe("false");
    expect(toggle().hasAttribute("aria-controls")).toBe(false);
    expect(screen.queryByText("Tokens in / out")).toBeNull();
    expect(document.querySelector("[data-usage]")).toBeNull();
    expect(window.localStorage.getItem(USAGE_KEY)).toBe("hidden");

    // Opened again later (a reload, another session): still hidden.
    first.app.unmount();
    open("plain_reply");
    await screen.findByRole("heading", { level: 1, name: "Fixture" });
    expect(toggle().getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("Tokens in / out")).toBeNull();

    await user.click(toggle());
    expect(toggle().getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("Tokens in / out")).toBeTruthy();
    expect(window.localStorage.getItem(USAGE_KEY)).toBe("shown");
  });

  it("stays on the session's other tabs", async () => {
    const registry = buildRegistry({
      "../features/notes/index.ts": {
        feature: defineFeature({
          id: "notes",
          session: { tabs: [{ id: "notes", label: "Notes", component: NotesTab }] },
        }),
      },
    });
    const server = new ScenarioServer(loadTranscript("plain_reply"));
    window.location.hash = `#/s/${server.session.id}/notes`;
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()], registry });
    expect(await screen.findByText("Notes here.")).toBeTruthy();
    expect(within(screen.getByTestId("session-usage")).getByText("Tokens in / out")).toBeTruthy();
  });

  it("gives a number cut short by its column in full when pointed at", async () => {
    open("plain_reply");
    await screen.findByRole("heading", { level: 1, name: "Fixture" });
    const tokens = document.querySelector('[data-usage="tokens"]') as HTMLElement;
    expect(tokens.parentElement?.getAttribute("title")).toBe(tokens.textContent);
    const changes = document.querySelector('[data-usage="changes"]') as HTMLElement;
    expect(changes.parentElement?.getAttribute("title")).toBe(
      `${changes.textContent}. Files changed counts a file once for each turn that touched it.`,
    );
  });
});

function NotesTab() {
  return <p>Notes here.</p>;
}

function BrokenTimeline(): never {
  throw new Error("timeline bug");
}
