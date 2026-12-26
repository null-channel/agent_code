import { AgentClient, type Connector } from "@agentcode/client";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { FakeServer, rpcError } from "../../test/fake-server";
import { loadTranscript } from "../../test/fixtures";
import { ScenarioServer } from "../../test/scenario-server";
import { Chat, type ChatProps } from "./Chat";

const clients: AgentClient[] = [];
afterEach(() => {
  for (const client of clients.splice(0)) client.close();
});

function chat(connect: Connector, overrides: Partial<ChatProps> = {}) {
  const client = new AgentClient({
    connect,
    client: { name: "mobile test", kind: "web", version: "0.1.0" },
  });
  clients.push(client);
  const props: ChatProps = {
    client,
    sessionId: "ses_0001",
    online: true,
    canOperate: true,
    ...overrides,
  };
  client.start();
  return { props, ...render(<Chat {...props} />) };
}

function message(): HTMLTextAreaElement {
  return screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
}

function button(name: string): HTMLButtonElement {
  return screen.getByRole<HTMLButtonElement>("button", { name });
}

async function send(text: string) {
  await screen.findByText("No messages yet.");
  fireEvent.change(message(), { target: { value: text } });
  fireEvent.click(button("Send"));
}

function recordedResult(scenario: string, client: string, id: number): unknown {
  const record = loadTranscript(scenario).records.find(
    (record) =>
      record.type === "message" &&
      record.client === client &&
      record.dir === "to_client" &&
      record.message.id === id,
  );
  return record?.type === "message" ? record.message.result : undefined;
}

describe("mobile conversation", () => {
  it("sends a follow-up, asks before a persistent approval, and releases the subscription", async () => {
    const server = new ScenarioServer(loadTranscript("permission_allowed"));
    const app = chat(server.connector);
    await send("script: permission\nClean the build directory");
    const card = await screen.findByRole("region", { name: "Approval requested" });
    fireEvent.click(within(card).getByRole("button", { name: "Always allow" }));
    expect(within(card).getByText(/Saves an allow rule for future requests\./)).toBeTruthy();
    expect(server.received.filter((request) => request.method === "request/respond")).toHaveLength(
      0,
    );
    fireEvent.click(within(card).getByRole("button", { name: "Cancel" }));
    fireEvent.click(within(card).getByRole("button", { name: "Allow once" }));
    await screen.findByText("build/", { selector: "code" });
    expect(server.errors).toEqual([]);
    expect(screen.queryByRole("region", { name: "Approval requested" })).toBeNull();
    expect(message().value).toBe("");
    app.unmount();
    await waitFor(() =>
      expect(server.received.some((request) => request.method === "session/unsubscribe")).toBe(
        true,
      ),
    );
  });

  it("submits structured answers only when the conversation can be operated", async () => {
    const server = new ScenarioServer(loadTranscript("question"));
    const app = chat(server.connector);
    await send("script: question\nSet up the release");
    await screen.findByRole("region", { name: "Agent question" });
    app.rerender(<Chat {...app.props} canOperate={false} />);
    expect(button("Answer").disabled).toBe(true);
    expect(button("Skip question").disabled).toBe(true);
    app.rerender(<Chat {...app.props} />);
    fireEvent.click(screen.getByRole("radio", { name: "dev" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Anything else?" }), {
      target: { value: "Run the tests first" },
    });
    fireEvent.click(button("Answer"));
    await screen.findByText("You answered: branch=dev, note=Run the tests first");
    expect(server.errors).toEqual([]);
  });

  it("interrupts a running turn", async () => {
    const server = new ScenarioServer(loadTranscript("interrupted_turn"));
    chat(server.connector);
    await send("script: interrupt\nWait for a long time");
    const stop = await screen.findByRole<HTMLButtonElement>("button", { name: "Stop" });
    await waitFor(() => expect(stop.disabled).toBe(false));
    fireEvent.click(stop);
    await screen.findByText("Turn interrupted.");
    expect(server.errors).toEqual([]);
  });

  it("keeps an offline draft across navigation and preserves it after a refusal", async () => {
    const server = new FakeServer();
    server.handler = (request) => {
      if (request.method === "session/subscribe") return recordedResult("plain_reply", "a", 3);
      if (request.method === "turn/start") throw rpcError(-32004, "A turn is already running.");
      return {};
    };
    const app = chat(server.connector, { online: false });
    fireEvent.change(message(), { target: { value: "Review the pending changes" } });
    expect(button("Send").disabled).toBe(true);
    expect(server.requests("turn/start")).toHaveLength(0);
    app.unmount();
    render(<Chat {...app.props} online />);
    await screen.findByText("No messages yet.");
    expect(message().value).toBe("Review the pending changes");
    fireEvent.click(button("Send"));
    expect((await screen.findByRole("alert")).textContent).toBe("A turn is already running.");
    expect(message().value).toBe("Review the pending changes");
    expect(server.requests("turn/start")).toHaveLength(1);
  });

  it("waits for an explicit retry after a dropped send and retains its idempotency key", async () => {
    const server = new FakeServer();
    server.handler = (request) => {
      if (request.method === "session/subscribe") return recordedResult("plain_reply", "a", 3);
      if (request.method === "turn/start") return undefined;
      return {};
    };
    const app = chat(server.connector);
    await send("Review the branch");
    await waitFor(() => expect(server.requests("turn/start")).toHaveLength(1));
    act(() => server.drop());
    await screen.findByText(/Delivery could not be confirmed/);
    await waitFor(() => expect(app.props.client.status.getSnapshot().state).toBe("connected"));
    expect(message().value).toBe("Review the branch");
    expect(server.requests("turn/start")).toHaveLength(1);
    fireEvent.click(button("Retry send"));
    await waitFor(() => expect(server.requests("turn/start")).toHaveLength(2));
    const [first, retry] = server.requests("turn/start");
    expect(retry?.params).toEqual(first?.params);
  });

  it("pages back from the oldest loaded item", async () => {
    const server = new FakeServer();
    server.handler = (request) => {
      if (request.method === "session/subscribe") return recordedResult("paging", "b", 2);
      if (request.method === "session/items") return recordedResult("paging", "b", 3);
      return {};
    };
    chat(server.connector);
    fireEvent.click(await screen.findByRole("button", { name: "Load earlier messages" }));
    await screen.findByText(/^script: plain prompt 3:/);
    expect(server.requests("session/items")[0]?.params).toEqual({
      before_item: "itm_0008",
      session_id: "ses_0001",
      limit: 40,
    });
    expect(screen.getByText(/^script: plain prompt 5:/)).toBeTruthy();
  });
});
