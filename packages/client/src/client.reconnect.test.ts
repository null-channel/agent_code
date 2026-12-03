import type { SessionId } from "@agentcode/protocol";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AgentClient } from "./client.js";
import type { ConnectionStatus } from "./options.js";
import type { SessionStore } from "./store/session-store.js";
import { CLIENT_INFO, FakeServer, waitFor } from "./test/fake-server.js";
import { loadTranscript, loadViews, viewJson } from "./test/fixtures.js";
import { ReplayServer } from "./test/replay-server.js";

afterEach(() => {
  vi.useRealTimers();
});

const NVIM = { name: "agentcode.nvim", version: "0.1.0", kind: "editor" } as const;

/** Plays a transcript against a real client and collects the views at its checkpoints. */
function replay(scenario: string) {
  const transcript = loadTranscript(`${scenario}.jsonl`);
  const expected = loadViews(`${scenario}.view.json`).views[0];
  const checkpoints: Record<string, unknown> = {};
  const box: { store?: SessionStore } = {};
  const server = new ReplayServer(transcript, "a", (name) => {
    if (box.store !== undefined) checkpoints[name] = viewJson(box.store.getSnapshot());
  });
  const client = new AgentClient({
    connect: server.connector,
    client: NVIM,
    backoff: { initialMs: 1, jitter: false },
  });
  client.start();
  return { server, client, expected, checkpoints, box };
}

describe("reconnect against recorded transcripts", () => {
  it("reconnect_replay: drops mid-stream, resubscribes with its last seq, applies the replay", async () => {
    const { server, client, expected, checkpoints, box } = replay("reconnect_replay");
    const created = await client.call("session/create", {
      agent_id: "mock",
      project_id: "prj_0001",
      title: "Reconnect",
    });
    const store = client.session(created.session.id);
    box.store = store;
    await waitFor(() => store.getSnapshot().sync === "synced");
    await client.call("turn/start", {
      session_id: created.session.id,
      input: [{ type: "text", text: "script: slow\nStream slowly" }],
    });
    await waitFor(() => server.done);
    await server.idle();
    expect(server.errors).toEqual([]);
    const resubscribe = server.received.filter((r) => r.method === "session/subscribe")[1];
    expect(resubscribe?.params).toEqual({ session_id: created.session.id, after_seq: 5 });
    expect(checkpoints).toEqual(expected?.checkpoints);
    expect(viewJson(store.getSnapshot())).toEqual(expected?.final);
    client.close();
  });

  it("reconnect_snapshot: gets a snapshot with the open request, then answers it", async () => {
    const { server, client, expected, checkpoints, box } = replay("reconnect_snapshot");
    const created = await client.call("session/create", {
      agent_id: "mock",
      project_id: "prj_0001",
      title: "Snapshot",
    });
    const id = created.session.id;
    const store = client.session(id);
    box.store = store;
    await waitFor(() => store.getSnapshot().sync === "synced");
    await client.call("turn/start", { session_id: id, input: [{ type: "text", text: "first" }] });
    await waitFor(() => store.getSnapshot().lastSeq === 8);
    await client.call("turn/start", { session_id: id, input: [{ type: "text", text: "second" }] });
    await waitFor(() => "after_snapshot" in checkpoints);
    const open = store.getSnapshot().openRequests[0];
    expect(open?.id).toBe("req_0001");
    await client.call("request/respond", {
      session_id: id,
      request_id: "req_0001",
      resolution: { type: "option", option_id: "allow" },
    });
    await waitFor(() => server.done);
    await server.idle();
    expect(server.errors).toEqual([]);
    expect(checkpoints).toEqual(expected?.checkpoints);
    expect(viewJson(store.getSnapshot())).toEqual(expected?.final);
    client.close();
  });

  it("slow_consumer: resubscribes by itself after sync.lost", async () => {
    const { server, client, expected, checkpoints, box } = replay("slow_consumer");
    const created = await client.call("session/create", {
      agent_id: "mock",
      project_id: "prj_0001",
      title: "Slow consumer",
    });
    const id = created.session.id;
    const store = client.session(id);
    box.store = store;
    await waitFor(() => store.getSnapshot().sync === "synced");
    await client.call("turn/start", { session_id: id, input: [{ type: "text", text: "long" }] });
    await waitFor(() => server.received.length === 5 && store.getSnapshot().sync === "synced");
    expect(server.received[4]?.params).toEqual({ session_id: id, after_seq: 0 });
    await client.call("turn/start", { session_id: id, input: [{ type: "text", text: "again" }] });
    await waitFor(() => server.done);
    await server.idle();
    expect(server.errors).toEqual([]);
    expect(checkpoints).toEqual(expected?.checkpoints);
    expect(viewJson(store.getSnapshot())).toEqual(expected?.final);
    client.close();
  });
});

describe("idempotent retry", () => {
  it("sends an unanswered mutating call again after a reconnect, with the same key", async () => {
    const server = new FakeServer();
    server.handler = (req) => {
      if (req.method !== "turn/start") return {};
      if (req.conn === 1) {
        server.drop();
        return undefined;
      }
      return { turn_id: "trn_1" };
    };
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      backoff: { initialMs: 1, jitter: false },
    });
    client.start();
    const result = await client.call("turn/start", {
      session_id: "ses_1",
      input: [{ type: "text", text: "hi" }],
    });
    expect(result).toEqual({ turn_id: "trn_1" });
    const sent = server.requests("turn/start");
    expect(sent).toHaveLength(2);
    expect(sent[0]?.conn).toBe(1);
    expect(sent[1]?.conn).toBe(2);
    expect(sent[1]?.params.idempotency_key).toBe(sent[0]?.params.idempotency_key);
    expect(sent[1]?.id).toBe(sent[0]?.id);
    client.close();
  });

  it("keeps a caller's own key for an earlier call that timed out", async () => {
    const server = new FakeServer();
    server.handler = () => ({ turn_id: "trn_1" });
    const client = new AgentClient({ connect: server.connector, client: CLIENT_INFO });
    client.start();
    await client.call("turn/start", { session_id: "ses_1", input: [], idempotency_key: "k1" }, {});
    expect(server.requests("turn/start")[0]?.params.idempotency_key).toBe("k1");
    client.close();
  });
});

describe("backoff and status", () => {
  it("backs off, and does not reset until a connection stays up", async () => {
    vi.useFakeTimers();
    const server = new FakeServer();
    server.refuse = new Error("refused");
    const statuses: ConnectionStatus[] = [];
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      backoff: { initialMs: 100, maxMs: 1000, jitter: false },
      stableAfterMs: 5000,
    });
    client.status.subscribe(() => statuses.push(client.status.getSnapshot()));
    client.start();
    const delays = () => statuses.flatMap((s) => (s.state === "disconnected" ? [s.retryInMs] : []));
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(100);
    await vi.advanceTimersByTimeAsync(200);
    expect(delays()).toEqual([100, 200, 400]);
    server.refuse = undefined;
    await vi.advanceTimersByTimeAsync(400);
    expect(client.status.getSnapshot().state).toBe("connected");
    // Drops before it was stable: the next delay keeps growing.
    server.drop();
    await vi.advanceTimersByTimeAsync(0);
    expect(delays().at(-1)).toBe(800);
    await vi.advanceTimersByTimeAsync(800);
    expect(client.status.getSnapshot().state).toBe("connected");
    // Stays up long enough: the backoff starts again from its first delay.
    await vi.advanceTimersByTimeAsync(5000);
    server.drop();
    await vi.advanceTimersByTimeAsync(0);
    expect(delays().at(-1)).toBe(100);
    await vi.advanceTimersByTimeAsync(100);
    expect(client.status.getSnapshot().state).toBe("connected");
    expect(statuses.filter((s) => s.state === "connecting").map((s) => s.attempt)).toEqual([
      1, 2, 3, 4, 5, 1,
    ]);
    client.close();
  });

  it("drops a connection whose keepalive ping goes unanswered, and reconnects", async () => {
    vi.useFakeTimers();
    const server = new FakeServer();
    server.handler = (req) => (req.method === "ping" && req.conn === 1 ? undefined : {});
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      keepaliveMs: 1000,
      backoff: { initialMs: 10, jitter: false },
    });
    client.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(client.status.getSnapshot().state).toBe("connected");
    await vi.advanceTimersByTimeAsync(2000);
    expect(client.status.getSnapshot()).toMatchObject({
      state: "disconnected",
      reason: "keepalive ping unanswered",
    });
    await vi.advanceTimersByTimeAsync(10);
    expect(client.status.getSnapshot().state).toBe("connected");
    await vi.advanceTimersByTimeAsync(3000);
    expect(server.connections).toHaveLength(2);
    client.close();
  });

  it("gives up after maxAttempts", async () => {
    vi.useFakeTimers();
    const server = new FakeServer();
    server.refuse = new Error("refused");
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      backoff: { initialMs: 10, jitter: false, maxAttempts: 2 },
    });
    client.start();
    await vi.advanceTimersByTimeAsync(100);
    expect(client.status.getSnapshot()).toMatchObject({ state: "disconnected", retryInMs: null });
    client.close();
  });

  it("restores a session after a reconnect and drops a gap by resubscribing", async () => {
    const server = new FakeServer();
    const sid = "ses_0001" as SessionId;
    server.handler = (req) => {
      if (req.method !== "session/subscribe") return {};
      if (req.params.after_seq === undefined) {
        return {
          mode: "snapshot",
          session: { id: sid, status: "idle", last_seq: 0 },
          turns: [],
          items: [],
          requests: [],
          in_flight: [],
          last_seq: 0,
          has_older: false,
        };
      }
      return { mode: "replay", events: [], in_flight: [], last_seq: req.params.after_seq };
    };
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      backoff: { initialMs: 1, jitter: false },
    });
    client.start();
    const store = client.session(sid);
    await waitFor(() => store.getSnapshot().sync === "synced");
    const ts = "2026-01-01T00:00:00.000Z";
    server.event({
      scope: "session",
      session_id: sid,
      seq: 1,
      ts,
      type: "session.updated",
      data: { title: "one" },
    });
    await waitFor(() => store.getSnapshot().lastSeq === 1);
    server.drop();
    await waitFor(() => server.requests("session/subscribe").length === 2);
    expect(server.requests("session/subscribe")[1]?.params).toEqual({
      session_id: sid,
      after_seq: 1,
    });
    // A gap: seq 3 after 1. The client resubscribes from 1.
    await waitFor(() => store.getSnapshot().sync === "synced");
    server.event({ scope: "session", session_id: sid, seq: 3, ts, type: "x.unknown", data: {} });
    await waitFor(() => server.requests("session/subscribe").length === 3);
    expect(server.requests("session/subscribe")[2]?.params).toEqual({
      session_id: sid,
      after_seq: 1,
    });
    await waitFor(() => store.getSnapshot().sync === "synced");
    client.close();
  });
});
