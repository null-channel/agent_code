// Regression tests for problems found in review: the server feed's list race, listeners
// that throw, results of an unknown mode, closing during the handshake, keepalive error
// replies, the token in the status, and non-finite numbers in usage formatting.

import type { SessionId } from "@agentcode/protocol";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AgentClient } from "./client.js";
import { CLIENT_INFO, FakeServer, INIT_RESULT, waitFor } from "./test/fake-server.js";
import { settle } from "./test/replay-server.js";
import { formatCompact, formatCount } from "./usage/format.js";

afterEach(() => {
  vi.useRealTimers();
});

const TS = "2026-01-01T00:00:00.000Z";
const SID = "ses_1" as SessionId;

const summary = (id: string, status: string) => ({
  id,
  project_id: "prj_1",
  agent_id: "mock",
  archived: false,
  status,
  workspace: { mode: "in_place", path: "/p" },
  created_at: TS,
  updated_at: TS,
});

const snapshot = {
  mode: "snapshot",
  session: { id: SID, status: "idle", last_seq: 0 },
  turns: [],
  items: [],
  requests: [],
  in_flight: [],
  last_seq: 0,
  has_older: false,
};

describe("review regressions", () => {
  it("keeps limit reports delivered alongside a subscribe reply", async () => {
    const server = new FakeServer();
    server.handler = (req) => {
      if (req.method !== "session/subscribe") return {};
      server.reply(req.id, snapshot);
      for (const limit of ["5h", "1w"]) {
        server.event({
          scope: "session",
          session_id: SID,
          ts: TS,
          type: "rate_limit.updated",
          data: { info: { limit, status: "allowed" } },
        });
      }
      return undefined;
    };
    const client = new AgentClient({ connect: server.connector, client: CLIENT_INFO });
    client.start();
    const store = client.session(SID);
    await waitFor(() => store.getSnapshot().sync === "synced");
    await settle();
    expect(store.getSnapshot().rateLimits.map((r) => r.limit)).toEqual(["1w", "5h"]);
    expect(store.getSnapshot().lastSeq).toBe(0);
    client.close();
  });

  it("keeps a server event that arrives while the lists load, even when a list predates it", async () => {
    const server = new FakeServer();
    let listId: number | undefined;
    server.handler = (req) => {
      if (req.method === "project/list") return { projects: [] };
      if (req.method === "agent/list") return { agents: [] };
      if (req.method === "session/list") {
        listId = req.id;
        return undefined;
      }
      return {};
    };
    const client = new AgentClient({ connect: server.connector, client: CLIENT_INFO });
    client.start();
    const store = client.server();
    await waitFor(() => listId !== undefined);
    // The list was read while the session was idle; the change reaches the client first.
    server.event({
      scope: "server",
      ts: TS,
      type: "session.changed",
      data: { session: summary("ses_1", "running") },
    });
    server.reply(listId as number, { items: [summary("ses_1", "idle")] });
    await waitFor(() => store.getSnapshot().sync === "synced");
    expect(store.getSnapshot().sessions.map((s) => s.status)).toEqual(["running"]);
    client.close();
  });

  it("keeps a session live when a view listener throws", async () => {
    const server = new FakeServer();
    server.handler = (req) => (req.method === "session/subscribe" ? snapshot : {});
    const client = new AgentClient({ connect: server.connector, client: CLIENT_INFO });
    const uncaught: unknown[] = [];
    const onError = (e: unknown) => uncaught.push(e);
    process.on("uncaughtException", onError);
    try {
      client.start();
      const store = client.session(SID);
      let calls = 0;
      store.subscribe(() => {
        calls += 1;
        if (calls === 1) throw new Error("render failed");
      });
      const other: number[] = [];
      store.subscribe(() => other.push(calls));
      await waitFor(() => store.getSnapshot().sync === "synced");
      server.event({
        scope: "session",
        session_id: SID,
        seq: 1,
        ts: TS,
        type: "session.updated",
        data: { title: "x" },
      });
      await waitFor(() => store.getSnapshot().lastSeq === 1);
      await settle();
      // The second listener still ran for the first change, and the error is reported.
      expect(other).toEqual([1, 2]);
      expect(uncaught).toHaveLength(1);
    } finally {
      process.off("uncaughtException", onError);
      client.close();
    }
  });

  it("backs off when a subscribe answers with a mode it does not know", async () => {
    vi.useFakeTimers();
    const server = new FakeServer();
    server.handler = (req) => (req.method === "session/subscribe" ? { mode: "future" } : {});
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      backoff: { initialMs: 1000, jitter: false },
    });
    client.start();
    client.session(SID);
    await vi.advanceTimersByTimeAsync(10);
    // Once as asked, once more for a snapshot, then only after the backoff delay.
    expect(server.requests("session/subscribe")).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1000);
    expect(server.requests("session/subscribe")).toHaveLength(3);
    client.close();
  });

  it("closes a connection still handshaking when the client is closed", async () => {
    const server = new FakeServer();
    server.handshake = () => undefined; // never answers initialize
    const client = new AgentClient({ connect: server.connector, client: CLIENT_INFO });
    client.start();
    await waitFor(() => server.requests("initialize").length === 1);
    client.close();
    await settle();
    expect(server.current?.state).toBe("closed");
    expect(client.status.getSnapshot().state).toBe("closed");
  });

  it("counts an error reply to a keepalive ping as an answer", async () => {
    vi.useFakeTimers();
    const server = new FakeServer();
    server.handler = (req) => {
      if (req.method === "ping") throw { code: -32603, message: "busy" };
      return {};
    };
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      keepaliveMs: 1000,
    });
    client.start();
    await vi.advanceTimersByTimeAsync(5000);
    expect(server.connections).toHaveLength(1);
    expect(client.status.getSnapshot().state).toBe("connected");
    client.close();
  });

  it("keeps the paired token out of the connection status", async () => {
    const server = new FakeServer();
    server.handshake = (req) =>
      req.method === "auth/pair/redeem"
        ? {
            secret: "act_secret",
            token: { id: "tok_1", name: "x", scopes: ["read"], created_at: TS },
          }
        : INIT_RESULT;
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      pairingCode: "ABCD",
    });
    client.start();
    await waitFor(() => client.status.getSnapshot().state === "connected");
    expect(JSON.stringify(client.status.getSnapshot())).not.toContain("act_secret");
    expect(client.currentToken).toBe("act_secret");
    client.close();
  });

  it("formats non-finite counts instead of throwing", () => {
    expect(formatCount(Number.NaN)).toBe("0");
    expect(formatCompact(Number.POSITIVE_INFINITY)).toBe("0");
  });
});
