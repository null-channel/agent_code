import type { AgentInfo, AnyEvent, Project, SessionSummary } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { AgentClient } from "../client.js";
import { CLIENT_INFO, FakeServer, waitFor } from "../test/fake-server.js";
import { loadTranscript, type MessageRecord } from "../test/fixtures.js";
import { ServerStore } from "./server-store.js";

const TS = "2026-01-01T00:00:00.000Z";

function summary(id: string, project: string, created: string, status = "idle"): SessionSummary {
  return {
    id: id as SessionSummary["id"],
    project_id: project as SessionSummary["project_id"],
    agent_id: "mock",
    archived: false,
    status,
    workspace: { mode: "in_place", path: "/p" },
    created_at: created,
    updated_at: created,
  };
}

const project = (id: string, name: string): Project => ({
  id: id as Project["id"],
  name,
  root: `/${name}`,
  git: true,
  created_at: TS,
});

const agent = (id: string, availability: string): AgentInfo =>
  ({
    id,
    name: id,
    driver: "mock",
    availability,
    capabilities: {},
    config: [],
    models: [],
  }) as unknown as AgentInfo;

function serverEvent(type: string, data: unknown): AnyEvent {
  return { scope: "server", ts: TS, type, data };
}

describe("server store", () => {
  it("follows the server_feed transcript", () => {
    const t = loadTranscript("server_feed.jsonl");
    const store = new ServerStore();
    const seen: string[] = [];
    for (const r of t.records) {
      if (r.type !== "message" || r.client !== "a" || r.message.method !== "event") continue;
      store.applyEvent((r as MessageRecord).message.params as AnyEvent);
      const s = store.getSnapshot().sessions[0];
      seen.push(s === undefined ? "none" : `${s.title}:${s.status}`);
    }
    expect(seen).toEqual(["Fed:idle", "Renamed:idle", "Renamed:running", "Renamed:idle", "none"]);
    expect(store.getSnapshot().sessionsByProject).toEqual({});
  });

  it("groups sessions by project, newest first, and keeps identity where nothing changed", () => {
    const store = new ServerStore();
    store.load({
      projects: [project("prj_1", "app"), project("prj_2", "lib")],
      sessions: [
        summary("ses_1", "prj_1", "2026-01-01T00:00:01.000Z"),
        summary("ses_2", "prj_1", "2026-01-01T00:00:03.000Z"),
        summary("ses_3", "prj_2", "2026-01-01T00:00:02.000Z"),
      ],
      agents: [agent("a1", "available")],
    });
    const v1 = store.getSnapshot();
    expect(v1.sync).toBe("synced");
    expect(v1.sessions.map((s) => s.id)).toEqual(["ses_2", "ses_3", "ses_1"]);
    expect(v1.sessionsByProject.prj_1?.map((s) => s.id)).toEqual(["ses_2", "ses_1"]);

    store.applyEvent(
      serverEvent("session.changed", {
        session: summary("ses_3", "prj_2", "2026-01-01T00:00:02.000Z", "running"),
      }),
    );
    const v2 = store.getSnapshot();
    expect(v2.sessionsByProject.prj_1).toBe(v1.sessionsByProject.prj_1);
    expect(v2.sessionsByProject.prj_2?.[0]?.status).toBe("running");
    expect(v2.projects).toBe(v1.projects);

    // The same content again: no change at all.
    store.applyEvent(
      serverEvent("session.changed", {
        session: summary("ses_3", "prj_2", "2026-01-01T00:00:02.000Z", "running"),
      }),
    );
    expect(store.getSnapshot()).toBe(v2);

    store.applyEvent(serverEvent("agent.changed", { agent: agent("a1", "unauthenticated") }));
    expect(store.getSnapshot().agents[0]?.availability).toBe("unauthenticated");
    store.applyEvent(serverEvent("agent.changed", { agent: agent("a1", "removed") }));
    expect(store.getSnapshot().agents.some((a) => a.id === "a1")).toBe(false);
    store.applyEvent(
      serverEvent("project.changed", { project: project("prj_3", "new"), removed: false }),
    );
    store.applyEvent(
      serverEvent("project.changed", { project: project("prj_1", "app"), removed: true }),
    );
    expect(store.getSnapshot().projects.map((p) => p.id)).toEqual(["prj_2", "prj_3"]);
    store.applyEvent(serverEvent("future.thing", {}));
    const v3 = store.getSnapshot();
    store.load({
      projects: v3.projects.map((p) => ({ ...p })),
      sessions: v3.sessions.map((s) => ({ ...s })),
      agents: v3.agents.map((a) => ({ ...a })),
    });
    expect(store.getSnapshot()).toBe(v3);
  });

  it("is filled by the client and reloaded after a reconnect", async () => {
    const server = new FakeServer();
    let listed = 0;
    server.handler = (req) => {
      switch (req.method) {
        case "project/list":
          return { projects: [project("prj_1", "app")] };
        case "agent/list":
          return { agents: [agent("a1", "available")] };
        case "session/list":
          listed += 1;
          if (req.params.cursor === undefined) {
            return { items: [summary("ses_1", "prj_1", TS)], next_cursor: "p2" };
          }
          return { items: [summary(`ses_${listed + 1}`, "prj_1", TS)] };
        default:
          return {};
      }
    };
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      backoff: { initialMs: 1, jitter: false },
    });
    client.start();
    const store = client.server();
    await waitFor(() => store.getSnapshot().sync === "synced");
    expect(server.received.map((r) => r.method).slice(0, 2)).toEqual([
      "initialize",
      "server/subscribe",
    ]);
    expect(store.getSnapshot().sessions.map((s) => s.id)).toEqual(["ses_3", "ses_1"]);
    server.event({
      scope: "server",
      ts: TS,
      type: "session.created",
      data: { session: summary("ses_9", "prj_1", "2026-01-02T00:00:00.000Z") },
    });
    await waitFor(() => store.getSnapshot().sessions.length === 3);
    server.drop();
    await waitFor(() => server.requests("server/subscribe").length === 2);
    await waitFor(() => store.getSnapshot().sync === "synced");
    expect(store.getSnapshot().sessions.map((s) => s.id)).toEqual(["ses_5", "ses_1"]);
    client.releaseServer();
    await waitFor(() => server.requests("server/unsubscribe").length === 1);
    client.close();
  });
});

const placed = (id: string, name: string, position?: number, archived?: boolean): Project => ({
  ...project(id, name),
  ...(position !== undefined ? { position } : {}),
  ...(archived !== undefined ? { archived } : {}),
});

const ids = (store: ServerStore) => store.getSnapshot().projects.map((p) => p.id);

describe("the project order", () => {
  it("is the server's: by position, then by name without one, ties by id", () => {
    const store = new ServerStore();
    store.load({
      projects: [
        placed("prj_a", "zeta"),
        placed("prj_b", "alpha"),
        placed("prj_c", "mid", 1),
        placed("prj_d", "first", 0),
        placed("prj_f", "alpha"),
        placed("prj_e", "alpha"),
      ],
      sessions: [],
      agents: [],
    });
    expect(ids(store)).toEqual(["prj_d", "prj_c", "prj_b", "prj_e", "prj_f", "prj_a"]);
  });

  it("compares names by code point, as the server does, not by locale", () => {
    // By code point: "B" (U+0042) < "a" (U+0061) < "é" (U+00E9) < "ﬁ" < an emoji
    // (U+1F600). UTF-16 code units would put the emoji (D83D...) before U+FB01.
    const store = new ServerStore();
    store.load({
      projects: [
        placed("prj_1", "😀"),
        placed("prj_2", "ﬁ"),
        placed("prj_3", "é"),
        placed("prj_4", "a"),
        placed("prj_5", "B"),
      ],
      sessions: [],
      agents: [],
    });
    expect(ids(store)).toEqual(["prj_5", "prj_4", "prj_3", "prj_2", "prj_1"]);
  });

  it("is kept on every project.changed, archived projects included", () => {
    const store = new ServerStore();
    store.load({
      projects: [placed("prj_1", "app"), placed("prj_2", "lib"), placed("prj_3", "web")],
      sessions: [],
      agents: [],
    });
    expect(ids(store)).toEqual(["prj_1", "prj_2", "prj_3"]);
    // `reordered`: positions come one project at a time.
    store.applyEvent(
      serverEvent("project.changed", {
        project: placed("prj_3", "web", 0),
        removed: false,
        reason: "reordered",
      }),
    );
    expect(ids(store)).toEqual(["prj_3", "prj_1", "prj_2"]);
    // A new project without a position goes by name among those without one.
    store.applyEvent(
      serverEvent("project.changed", { project: placed("prj_4", "aaa"), removed: false }),
    );
    expect(ids(store)).toEqual(["prj_3", "prj_4", "prj_1", "prj_2"]);
    // `updated`: an archived project stays in the view, in its place.
    store.applyEvent(
      serverEvent("project.changed", {
        project: placed("prj_1", "app", undefined, true),
        removed: false,
        reason: "updated",
      }),
    );
    expect(ids(store)).toEqual(["prj_3", "prj_4", "prj_1", "prj_2"]);
    expect(store.getSnapshot().projects[2]?.archived).toBe(true);
  });

  it("applies a reorder's answer all at once; its events then change nothing", () => {
    const store = new ServerStore();
    store.load({
      projects: [placed("prj_1", "app", 0), placed("prj_2", "lib", 1), placed("prj_3", "web", 2)],
      sessions: [],
      agents: [],
    });
    const answer = [
      placed("prj_3", "web", 0),
      placed("prj_1", "app", 1),
      placed("prj_2", "lib", 2),
    ];
    store.applyReply("project/reorder", { projects: answer });
    const after = store.getSnapshot();
    expect(ids(store)).toEqual(["prj_3", "prj_1", "prj_2"]);
    for (const p of answer) {
      store.applyEvent(
        serverEvent("project.changed", { project: p, removed: false, reason: "reordered" }),
      );
      expect(store.getSnapshot()).toBe(after);
    }
    // Other answers are applied too; unknown methods and shapes change nothing.
    store.applyReply("project/update", { project: placed("prj_1", "app", 1, true) });
    expect(store.getSnapshot().projects[1]?.archived).toBe(true);
    const held = store.getSnapshot();
    store.applyReply("project/list", { projects: [] });
    store.applyReply("project/reorder", { projects: "nope" });
    store.applyReply("project/update", null);
    expect(store.getSnapshot()).toBe(held);
  });

  it("applies session/update's answer as a summary", () => {
    const store = new ServerStore();
    store.load({
      projects: [project("prj_1", "app")],
      sessions: [summary("ses_1", "prj_1", TS)],
      agents: [],
    });
    const session = {
      ...summary("ses_1", "prj_1", TS),
      title: "Renamed",
      archived: true,
      capabilities: {},
      config: {},
      usage: {},
      last_seq: 3,
    };
    store.applyReply("session/update", { session });
    const held = store.getSnapshot().sessions[0];
    expect(held).toEqual({ ...summary("ses_1", "prj_1", TS), title: "Renamed", archived: true });
  });

  it("is applied by the client from the call's answer", async () => {
    const server = new FakeServer();
    server.handler = (req) => {
      switch (req.method) {
        case "project/list":
          return { projects: [placed("prj_1", "app"), placed("prj_2", "lib")] };
        case "agent/list":
          return { agents: [] };
        case "session/list":
          return { items: [] };
        case "project/reorder":
          // No events at all: the answer alone moves the projects.
          return { projects: [placed("prj_2", "lib", 0), placed("prj_1", "app", 1)] };
        default:
          return {};
      }
    };
    const client = new AgentClient({
      connect: server.connector,
      client: CLIENT_INFO,
      backoff: { initialMs: 1, jitter: false },
    });
    client.start();
    const store = client.server();
    await waitFor(() => store.getSnapshot().sync === "synced");
    expect(ids(store)).toEqual(["prj_1", "prj_2"]);
    await client.call("project/reorder", { project_ids: ["prj_2" as Project["id"]] });
    expect(ids(store)).toEqual(["prj_2", "prj_1"]);
    client.releaseServer();
    client.close();
  });
});
