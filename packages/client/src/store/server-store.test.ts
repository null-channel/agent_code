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
