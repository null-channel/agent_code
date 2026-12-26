import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { loadTranscript } from "../test/fixtures";
import { ScenarioServer } from "../test/scenario-server";
import { MobileConnection } from "./connection";
import { MobileApp } from "./MobileApp";

let connection: MobileConnection;
afterEach(() => connection.disconnect());

it("prefills only the address in a Wi-Fi development build", () => {
  const meta = document.createElement("meta");
  meta.name = "agentcode-dev-server";
  meta.content = "192.168.1.20:7433";
  document.head.append(meta);
  try {
    connection = new MobileConnection();
    render(<MobileApp connection={connection} />);
    expect(screen.getByLabelText("Server address")).toHaveProperty("value", meta.content);
    expect(screen.getByText("wss://192.168.1.20:7433/ws")).toBeTruthy();
    expect(screen.getByLabelText("One-time code")).toHaveProperty("value", "");
  } finally {
    meta.remove();
  }
});

async function openFixture(readOnly = false) {
  const server = new ScenarioServer(loadTranscript("plain_reply"));
  if (readOnly) server.init.scopes = ["read"];
  connection = new MobileConnection(server.connectorFor);
  render(<MobileApp connection={connection} />);
  fireEvent.change(screen.getByLabelText("Server address"), {
    target: { value: "devbox.test:7433" },
  });
  fireEvent.click(screen.getByRole("radio", { name: "Server token" }));
  fireEvent.change(screen.getByPlaceholderText("act_…"), { target: { value: "act_test" } });
  fireEvent.click(screen.getByRole("button", { name: "Connect" }));
  fireEvent.click(await screen.findByRole("button", { name: /Fixture/ }));
  await waitFor(() =>
    expect(server.received.some((r) => r.method === "session/subscribe")).toBe(true),
  );
  return server;
}

it("opens an existing chat, sends a follow-up, receives the reply and handles Android Back", async () => {
  const server = await openFixture();
  const text = "script: plain\nHello there";
  const input = await screen.findByLabelText("Message");
  fireEvent.change(input, { target: { value: text } });
  const send = screen.getByRole("button", { name: "Send" });
  await waitFor(() => expect(send.hasAttribute("disabled")).toBe(false));
  fireEvent.click(send);
  await screen.findByText(/You said: Hello there/);
  expect(server.errors).toEqual([]);
  expect(server.received.filter((r) => r.method === "turn/start")).toHaveLength(1);

  const back = () => window.dispatchEvent(new Event("mobileback", { cancelable: true }));
  act(() => {
    expect(back()).toBe(false);
  });
  expect(screen.getByRole("heading", { name: "Chats" })).toBeTruthy();
  expect(back()).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Disconnect" }));
  fireEvent.click(screen.getByRole("button", { name: "Disconnect now" }));
  expect(screen.getByLabelText("One-time code")).toHaveProperty("value", "");
  expect(screen.queryByText(/Hello there/)).toBeNull();
});

it("keeps read-only connections in review mode", async () => {
  const server = await openFixture(true);
  await screen.findByText(/Read only/);
  expect(screen.getByLabelText("Message")).toHaveProperty("readOnly", true);
  expect(screen.getByRole("button", { name: "Send" }).hasAttribute("disabled")).toBe(true);
  expect(server.received.some((r) => r.method === "turn/start")).toBe(false);
});

it("resyncs the chat list without reauthenticating or losing the search", async () => {
  const server = await openFixture();
  fireEvent.click(screen.getByRole("button", { name: "Back to chats" }));
  const search = screen.getByLabelText("Search chats");
  fireEvent.change(search, { target: { value: "Fixt" } });
  fireEvent.click(screen.getByRole("button", { name: "Sync chats" }));
  await waitFor(() =>
    expect(server.received.filter((r) => r.method === "session/list")).toHaveLength(2),
  );
  expect(server.received.filter((r) => r.method === "initialize")).toHaveLength(1);
  expect(search).toHaveProperty("value", "Fixt");
  expect(await screen.findByRole("button", { name: "New session" })).toBeTruthy();
});
