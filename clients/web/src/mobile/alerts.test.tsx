import type { SessionStatus } from "@agentcode/protocol";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { machine, project, summary, TS } from "../app/sidebar/test-world";
import { FakeServer, INIT_RESULT } from "../test/fake-server";
import { loadViews } from "../test/fixtures";
import { watchAgents } from "./alerts";
import { MobileConnection } from "./connection";
import { MobileApp } from "./MobileApp";

const chat = summary("ses_0001", "prj_0001", "Release");
let connection: MobileConnection;
let stop: (() => void) | undefined;
afterEach(() => {
  stop?.();
  stop = undefined;
  connection.close();
});

async function setup(scenario = "plain_reply", ssh = false) {
  const server = new FakeServer();
  const relay = machine("mch_box", "workstation");
  const folder = project(chat.project_id, "Project", ssh ? { machine_id: relay.id } : {});
  const turn = loadViews(scenario)[0]?.final.turns.at(-1)?.turn;
  let session = chat;
  server.handshake = () => ({
    ...INIT_RESULT,
    capabilities: { ...INIT_RESULT.capabilities, machines: ssh },
  });
  server.handler = ({ method }) => {
    switch (method) {
      case "machine/list":
        return { machines: [relay] };
      case "project/list":
        return { projects: [folder] };
      case "agent/list":
        return { agents: [] };
      case "session/list":
        return { items: [session] };
      case "session/subscribe":
        return {
          mode: "snapshot",
          session,
          turns: [turn],
          requests: [],
          items: [],
          in_flight: [],
          last_seq: 10,
          has_older: false,
        };
      default:
        return {};
    }
  };
  connection = new MobileConnection(server.connectorFor);
  connection.connect("box", "act_test", "token");
  await waitFor(() =>
    expect(connection.getSnapshot().active?.server.getSnapshot().sync).toBe("synced"),
  );
  const active = connection.getSnapshot().active;
  if (!active) throw new Error("No connection");
  function change(status: SessionStatus, title = chat.title) {
    session = { ...session, status, title: title ?? "" };
    server.event({ scope: "server", type: "session.changed", ts: TS, data: { session } });
  }
  const send = vi.fn();
  const start = () => {
    stop = watchAgents(active.client, active.server, send);
  };
  return { server, active, change, send, start };
}

it.each([
  ["plain_reply", "done", false],
  ["failed_turn", "error", true],
  ["interrupted_turn", null, true],
] as const)(
  "checks the actual outcome of %s, even for a fast unopened chat",
  async (scenario, kind, ssh) => {
    const { server, change, send, start } = await setup(scenario, ssh);
    start();
    change("running");
    change("idle");
    change("idle");
    await waitFor(() => expect(server.requests("session/unsubscribe")).toHaveLength(1));
    expect(server.requests("session/subscribe")).toHaveLength(1);
    expect(send.mock.calls).toEqual(kind ? [[{ id: chat.id, title: chat.title, kind }]] : []);
  },
);

it("alerts once on an SSH machine's waiting and error transitions and clears stale alerts", async () => {
  const { active, change, start, send, server } = await setup("question", true);
  change("error");
  await waitFor(() => expect(active.server.session(chat.id)?.status).toBe("error"));
  start();
  change("error", "Renamed");
  change("running");
  change("waiting");
  change("waiting", "Still waiting");
  change("running");
  change("error");
  await waitFor(() => expect(send).toHaveBeenCalledTimes(3));
  expect(send.mock.calls).toEqual([
    [{ id: chat.id, title: chat.title, kind: "input" }],
    [{ id: chat.id, kind: "clear" }],
    [{ id: chat.id, title: chat.title, kind: "error" }],
  ]);
  expect(server.requests("session/subscribe")).toHaveLength(0);
  change("idle");
  await waitFor(() => expect(send).toHaveBeenCalledTimes(4));
  expect(send).toHaveBeenLastCalledWith({ id: chat.id, kind: "clear" });
});

it("compares the resynced list with the previous one and ignores repeated syncs and archives", async () => {
  const { active, start, send } = await setup();
  const { server } = active;
  start();
  function reload(status: SessionStatus, archived = false) {
    server.setLoading();
    server.load({ projects: [], agents: [], sessions: [{ ...chat, status, archived }] });
  }
  reload("running");
  reload("waiting");
  reload("waiting");
  reload("error", true);
  reload("error");
  expect(send.mock.calls).toEqual([
    [{ id: chat.id, title: chat.title, kind: "input" }],
    [{ id: chat.id, kind: "clear" }],
  ]);
});

it("releases an outstanding result check when monitoring stops", async () => {
  const { server, start, send, change } = await setup();
  server.handler = () => undefined;
  start();
  change("running");
  change("idle");
  await waitFor(() => expect(server.requests("session/subscribe")).toHaveLength(1));
  stop?.();
  stop = undefined;
  change("error");
  await waitFor(() => expect(server.requests("session/unsubscribe")).toHaveLength(1));
  expect(send).not.toHaveBeenCalled();
});

it("waits for native opt-in, opens only a known chat on tap and tears down on disconnect", async () => {
  const { change, server } = await setup();
  const channel = new MessageChannel();
  const sent: string[] = [];
  channel.port2.onmessage = ({ data }) => sent.push(data);
  const app = render(<MobileApp connection={connection} alerts={channel.port1} />);
  try {
    const button = screen.getByRole("button", { name: "Agent alerts" });
    fireEvent.click(button);
    await waitFor(() => expect(sent).toEqual(["connect", "settings"]));
    channel.port2.postMessage("on");
    await waitFor(() => expect(button.getAttribute("aria-pressed")).toBe("true"));
    act(() => change("waiting"));
    await waitFor(() => expect(sent).toHaveLength(3));
    expect(JSON.parse(sent[2] ?? "")).toEqual({ kind: "input", id: chat.id, title: chat.title });
    channel.port2.postMessage("open:ses_unknown");
    channel.port2.postMessage(`open:${chat.id}`);
    await screen.findByRole("button", { name: "Back to chats" });
    await waitFor(() => expect(server.requests("session/subscribe")).toHaveLength(1));
    expect(server.requests("session/subscribe")[0]?.params.session_id).toBe(chat.id);
    act(() => connection.disconnect());
    await waitFor(() => expect(sent.at(-1)).toBe("disconnect"));
  } finally {
    app.unmount();
    channel.port1.close();
    channel.port2.close();
  }
});
