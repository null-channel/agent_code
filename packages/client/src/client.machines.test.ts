import type { AnyEvent, Machine, Project, SessionId, SessionSummary } from "@agentcode/protocol";
import { ERROR_CODES } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { ensureCheckout } from "./checkout.js";
import { AgentClient } from "./client.js";
import { isClientError, isUnavailable, unavailableMachine } from "./errors.js";
import { projectGroups } from "./store/groups.js";
import {
  CLIENT_INFO,
  FakeServer,
  INIT_RESULT,
  type Received,
  waitFor,
} from "./test/fake-server.js";
import { machine, project, summary, TS } from "./test/machines.js";
import { settle } from "./test/replay-server.js";

const APP = "github.com/me/app";
const WITH_MACHINES = {
  ...INIT_RESULT,
  capabilities: { ...INIT_RESULT.capabilities, machines: true, projects: { create: true } },
};

function machineChanged(m: Machine, removed = false): AnyEvent {
  return { scope: "server", ts: TS, type: "machine.changed", data: { machine: m, removed } };
}

interface Lists {
  projects: Project[];
  sessions: SessionSummary[];
  machines: Machine[];
}

/** Answers the lists from `state`, which a test can change; `session/list` in pages of one. */
function listHandler(state: Lists): (req: Received) => unknown {
  return (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: state.projects };
      case "agent/list":
        return { agents: [] };
      case "machine/list":
        return { machines: state.machines };
      case "session/list": {
        const at = typeof req.params.cursor === "string" ? Number(req.params.cursor) : 0;
        const items = state.sessions.slice(at, at + 1);
        const next = at + 1 < state.sessions.length ? { next_cursor: String(at + 1) } : {};
        return { items, ...next };
      }
      default:
        return {};
    }
  };
}

/** A relaying server and a started client. */
function relayServer(state: Lists) {
  const server = new FakeServer();
  server.handshake = () => WITH_MACHINES;
  server.handler = listHandler(state);
  const client = new AgentClient({
    connect: server.connector,
    client: CLIENT_INFO,
    backoff: { initialMs: 1, jitter: false },
  });
  client.start();
  return { server, client };
}

describe("machines in the server view", () => {
  it("lists machines and every page of sessions, and lists again when a machine connects", async () => {
    const state = {
      projects: [project("prj_1", "app", { key: APP })],
      sessions: [
        summary("ses_1", "prj_1", "2026-01-01T00:00:01.000Z"),
        summary("ses_2", "prj_1", "2026-01-01T00:00:02.000Z"),
        summary("ses_3", "prj_1", "2026-01-01T00:00:03.000Z"),
      ],
      machines: [machine("mch_a", "connecting")],
    };
    const { server, client } = relayServer(state);
    const store = client.server();
    await waitFor(() => store.getSnapshot().sync === "synced");
    expect(store.getSnapshot().machines.map((m) => m.id)).toEqual(["mch_a"]);
    expect(store.getSnapshot().sessions).toHaveLength(3);
    expect(server.requests("session/list")).toHaveLength(3);

    // The machine connects: its projects and sessions are listed again.
    state.projects = [...state.projects, project("prj_2", "app", { key: APP, machine: "mch_a" })];
    state.sessions = [...state.sessions, summary("ses_4", "prj_2", "2026-01-01T00:00:04.000Z")];
    server.event(machineChanged(machine("mch_a", "connected")));
    await waitFor(() => store.getSnapshot().sessions.length === 4);
    const v = store.getSnapshot();
    expect(v.machines[0]?.status).toBe("connected");
    expect(v.sync).toBe("synced");
    expect(projectGroups(v)[0]?.members.map((m) => m.machineId)).toEqual([null, "mch_a"]);
    expect(server.requests("project/list")).toHaveLength(2);

    // A change that does not connect or disconnect lists nothing again.
    server.event(machineChanged({ ...machine("mch_a", "connected"), name: "renamed" }));
    await waitFor(() => store.getSnapshot().machines[0]?.name === "renamed");
    await settle();
    expect(server.requests("project/list")).toHaveLength(2);

    // Removed: it leaves the view, and its projects and sessions with the relist.
    state.projects = state.projects.slice(0, 1);
    state.sessions = state.sessions.slice(0, 3);
    server.event(machineChanged(machine("mch_a", "connected"), true));
    await waitFor(() => store.getSnapshot().sessions.length === 3);
    expect(store.getSnapshot().machines).toEqual([]);
    expect(store.getSnapshot().projects.map((p) => p.id)).toEqual(["prj_1"]);
    client.releaseServer();
    client.close();
  });

  it("asks no machine/list of a server without the capability; method_not_found is empty", async () => {
    const plain = new FakeServer();
    plain.handler = listHandler({ projects: [], sessions: [], machines: [] });
    const c1 = new AgentClient({ connect: plain.connector, client: CLIENT_INFO });
    c1.start();
    const s1 = c1.server();
    await waitFor(() => s1.getSnapshot().sync === "synced");
    expect(plain.requests("machine/list")).toEqual([]);
    expect(s1.getSnapshot().machines).toEqual([]);
    c1.close();

    const old = new FakeServer();
    old.handshake = () => WITH_MACHINES;
    old.handler = (req) => {
      if (req.method === "machine/list") {
        throw { code: ERROR_CODES.method_not_found, message: "no such method" };
      }
      return plain.handler(req, plain);
    };
    const c2 = new AgentClient({ connect: old.connector, client: CLIENT_INFO });
    c2.start();
    const s2 = c2.server();
    await waitFor(() => s2.getSnapshot().sync === "synced");
    expect(old.requests("machine/list")).toHaveLength(1);
    expect(s2.getSnapshot().machines).toEqual([]);
    c2.close();
  });
});

const SNAPSHOT = (id: SessionId) => ({
  mode: "snapshot",
  session: { id, status: "idle", last_seq: 0 },
  turns: [],
  items: [],
  requests: [],
  in_flight: [],
  last_seq: 0,
  has_older: false,
});

describe("unavailable", () => {
  it("marks a session unreachable, waits without a timer, and subscribes when its machine connects", async () => {
    const sid = "ses_0001" as SessionId;
    let reachable = false;
    const { server, client } = relayServer({
      projects: [],
      sessions: [],
      machines: [machine("mch_a", "disconnected")],
    });
    const base = server.handler;
    server.handler = (req, s) => {
      if (req.method === "session/subscribe") {
        if (!reachable) {
          throw {
            code: ERROR_CODES.unavailable,
            message: "devbox is not connected",
            data: { machine_id: "mch_a" },
          };
        }
        return SNAPSHOT(sid);
      }
      if (req.method === "turn/start") {
        throw { code: -32008, message: "not connected", data: { machine_id: "mch_a" } };
      }
      return base(req, s);
    };
    const feed = client.server();
    const store = client.session(sid);
    await waitFor(() => store.getSnapshot().unreachable !== null);
    expect(store.getSnapshot().unreachable).toEqual({ machineId: "mch_a" });
    expect(store.getSnapshot().error).toBeNull();
    // No retry on a timer: the backoff here is 1 ms, so a timer would have fired many times.
    await new Promise((r) => setTimeout(r, 30));
    expect(server.requests("session/subscribe")).toHaveLength(1);

    // Another call fails with an error a UI can recognise.
    const error = await client
      .call("turn/start", { session_id: sid, input: [] })
      .catch((e: unknown) => e);
    expect(isUnavailable(error)).toBe(true);
    expect(unavailableMachine(error)).toBe("mch_a");
    expect(unavailableMachine(new Error("x"))).toBeUndefined();

    // Another machine connecting changes nothing; this one does.
    server.event(machineChanged(machine("mch_b", "connected")));
    await settle();
    expect(server.requests("session/subscribe")).toHaveLength(1);
    reachable = true;
    server.event(machineChanged(machine("mch_a", "connected")));
    await waitFor(() => store.getSnapshot().sync === "synced");
    expect(store.getSnapshot().unreachable).toBeNull();
    expect(server.requests("session/subscribe")).toHaveLength(2);
    expect(feed.getSnapshot().machines.find((m) => m.id === "mch_a")?.status).toBe("connected");
    client.close();
  });

  it("marks a live session unreachable when the resubscribe after sync.lost fails", async () => {
    const sid = "ses_0002" as SessionId;
    let reachable = true;
    const { server, client } = relayServer({ projects: [], sessions: [], machines: [] });
    const base = server.handler;
    server.handler = (req, s) => {
      if (req.method !== "session/subscribe") return base(req, s);
      if (reachable) return SNAPSHOT(sid);
      throw { code: ERROR_CODES.unavailable, message: "gone", data: { machine_id: "mch_a" } };
    };
    client.server();
    const store = client.session(sid);
    await waitFor(() => store.getSnapshot().sync === "synced");
    reachable = false;
    server.event({ scope: "session", session_id: sid, ts: TS, type: "sync.lost", data: {} });
    await waitFor(() => store.getSnapshot().unreachable !== null);
    expect(store.getSnapshot().sync).toBe("lost");
    reachable = true;
    server.event(machineChanged(machine("mch_a", "connected")));
    await waitFor(() => store.getSnapshot().sync === "synced");
    expect(server.requests("session/subscribe")[2]?.params).toEqual({
      session_id: sid,
      after_seq: 0,
    });
    client.close();
  });
});

describe("ensureCheckout", () => {
  it("returns the checkout there, or clones it first without the default time limit", async () => {
    const state: Lists = {
      projects: [project("prj_1", "app", { key: APP })],
      sessions: [],
      machines: [machine("mch_a")],
    };
    const server = new FakeServer();
    server.handshake = () => WITH_MACHINES;
    const base = listHandler(state);
    server.handler = (req, s) => {
      if (req.method !== "project/create") return base(req);
      // Answers later than the client's default call time limit.
      setTimeout(
        () => s.reply(req.id, { project: project("prj_2", "app", { key: APP, machine: "mch_a" }) }),
        60,
      );
      return undefined;
    };
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      callTimeoutMs: 20,
    });
    client.start();
    const store = client.server();
    await waitFor(() => store.getSnapshot().sync === "synced");
    const group = projectGroups(store.getSnapshot())[0];
    if (group === undefined) throw new Error("no group");
    expect((await ensureCheckout(client, group, null)).id).toBe("prj_1");
    expect(server.requests("project/create")).toEqual([]);
    const made = await ensureCheckout(client, group, "mch_a" as Machine["id"]);
    expect(made.id).toBe("prj_2");
    const sent = server.requests("project/create")[0]?.params;
    expect(sent?.url).toBe(`https://${APP}.git`);
    expect(sent?.machine_id).toBe("mch_a");
    expect(typeof sent?.idempotency_key).toBe("string");
    // The answer is in the view at once, so the group has the new member.
    expect(projectGroups(store.getSnapshot())[0]?.members.map((m) => m.machineId)).toEqual([
      null,
      "mch_a",
    ]);

    const alone = projectGroups({
      ...store.getSnapshot(),
      projects: [project("prj_9", "notes")],
    })[0];
    if (alone === undefined) throw new Error("no group");
    const error = await ensureCheckout(client, alone, "mch_a" as Machine["id"]).catch(
      (e: unknown) => e,
    );
    expect(isClientError(error, "invalid_request")).toBe(true);
    client.close();
  });
});
