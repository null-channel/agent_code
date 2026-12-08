// Plays one client's side of a recorded scenario to the app, over the in-memory transport.
//
// The app makes calls the recording does not have (the server feed: `server/subscribe`, the
// lists), and does not make the recording's `session/create`. So:
// - `initialize` gets the recorded answer.
// - The feed calls are answered from the recorded session: one project, one agent, the
//   session's summary.
// - Every session call (`session/subscribe`, `turn/start`, `request/respond`, ...) must be
//   the next recorded request, by method, with the same params (idempotency keys aside).
//   It gets the recorded response, then the recorded notifications up to the next request.
//   A recorded disconnect closes the connection; the app's reconnect continues the script.

import { type Connector, memoryConnector, type Transport } from "@agentcode/client";
import type {
  AgentInfo,
  InitializeResult,
  Project,
  ProjectId,
  Session,
  SessionSummary,
} from "@agentcode/protocol";
import type { FixtureRecord, MessageRecord, Transcript } from "./fixtures";

const FEED = new Set([
  "server/subscribe",
  "server/unsubscribe",
  "project/list",
  "agent/list",
  "session/list",
  "session/unsubscribe",
  "ping",
]);

export interface ScenarioOptions {
  /** Compare request params to the recording. Default true. */
  readonly checkParams?: boolean;
}

export class ScenarioServer {
  readonly connector: Connector;
  readonly connectorFor = (_url: string): Connector => this.connector;
  /** Mismatches between what the app sent and the recording. */
  readonly errors: string[] = [];
  /** Every request received. */
  readonly received: { method: string; params: Record<string, unknown> }[] = [];
  readonly session: Session;
  readonly init: InitializeResult;
  private readonly records: readonly FixtureRecord[];
  private pos: number;
  private transport: Transport | undefined;
  private queue: Promise<void> = Promise.resolve();

  constructor(
    transcript: Transcript,
    client = "a",
    private readonly options: ScenarioOptions = {},
  ) {
    this.records = transcript.records.filter((r) => r.client === client);
    const responseTo = (method: string): unknown => {
      const i = this.records.findIndex(
        (r) => r.type === "message" && r.dir === "to_server" && r.message.method === method,
      );
      const req = this.records[i] as MessageRecord;
      const res = this.records.find(
        (r, j) =>
          j > i &&
          r.type === "message" &&
          r.dir === "to_client" &&
          r.conn === req.conn &&
          r.message.id === req.message.id,
      ) as MessageRecord;
      return res.message.result;
    };
    this.init = responseTo("initialize") as InitializeResult;
    this.session = (responseTo("session/create") as { session: Session }).session;
    // The script starts at the first subscribe; creating the session happened "before".
    this.pos = this.records.findIndex(
      (r) =>
        r.type === "message" && r.dir === "to_server" && r.message.method === "session/subscribe",
    );
    this.connector = memoryConnector((server) => {
      this.transport = server;
      server.onMessage((text) => {
        this.queue = this.queue.then(() => this.handle(server, text));
      });
    });
  }

  get project(): Project {
    const root = this.session.workspace.path;
    return {
      id: this.session.project_id as ProjectId,
      name: root.split("/").pop() ?? "project",
      root,
      git: false,
      created_at: this.session.created_at,
    };
  }

  get agent(): AgentInfo {
    return {
      id: this.session.agent_id,
      name: "Mock Agent",
      driver: "mock",
      availability: "available",
      capabilities: this.session.capabilities,
      config: [],
      models: [],
    };
  }

  get summary(): SessionSummary {
    const s = this.session;
    const out: SessionSummary = {
      id: s.id,
      project_id: s.project_id,
      agent_id: s.agent_id,
      archived: s.archived,
      status: s.status,
      created_at: s.created_at,
      updated_at: s.updated_at,
      workspace: s.workspace,
    };
    if (s.title !== undefined) out.title = s.title;
    return out;
  }

  /** True once every record was played. */
  get done(): boolean {
    return this.pos >= this.records.length;
  }

  /** The next request the script waits for. */
  get nextRequest(): string | undefined {
    const r = this.records[this.pos];
    return r?.type === "message" && r.dir === "to_server" ? r.message.method : undefined;
  }

  private reply(server: Transport, id: unknown, result: unknown): void {
    if (server.state === "open") server.send(JSON.stringify({ jsonrpc: "2.0", id, result }));
  }

  private async handle(server: Transport, text: string): Promise<void> {
    const msg = JSON.parse(text) as {
      id?: unknown;
      method?: string;
      params?: Record<string, unknown>;
    };
    if (typeof msg.method !== "string" || msg.id === undefined) return;
    const params = msg.params ?? {};
    this.received.push({ method: msg.method, params });
    switch (msg.method) {
      case "initialize":
        this.reply(server, msg.id, this.init);
        return;
      case "project/list":
        this.reply(server, msg.id, { projects: [this.project] });
        return;
      case "agent/list":
        this.reply(server, msg.id, { agents: [this.agent] });
        return;
      case "session/list":
        this.reply(server, msg.id, { items: [this.summary] });
        return;
      // What the app asks beside the recording, of a server with these capabilities.
      case "machine/list":
        this.reply(server, msg.id, { machines: [] });
        return;
      case "workspace/status":
        this.reply(server, msg.id, { git: false, changed: 0, published: false });
        return;
      default:
        if (FEED.has(msg.method)) {
          this.reply(server, msg.id, {});
          return;
        }
    }
    this.skipHandshakes();
    const next = this.records[this.pos];
    if (
      next?.type !== "message" ||
      next.dir !== "to_server" ||
      next.message.method !== msg.method
    ) {
      this.errors.push(`expected ${describe(next)}, got ${msg.method}`);
      return;
    }
    if (this.options.checkParams !== false && msg.method !== "session/subscribe") {
      const { idempotency_key: _a, ...got } = params;
      const { idempotency_key: _b, ...want } = (next.message.params ?? {}) as Record<
        string,
        unknown
      >;
      if (JSON.stringify(sortKeys(got)) !== JSON.stringify(sortKeys(want))) {
        this.errors.push(
          `${msg.method}: params ${JSON.stringify(got)} differ from the recording ${JSON.stringify(want)}`,
        );
      }
    }
    this.pos += 1;
    const res = this.records[this.pos];
    if (res?.type === "message" && res.dir === "to_client" && res.message.id === next.message.id) {
      this.pos += 1;
      if (server.state === "open") server.send(JSON.stringify({ ...res.message, id: msg.id }));
    }
    await this.play(server);
  }

  /** Steps over a recorded reconnect's `initialize` and its answer (answered by `handle`). */
  private skipHandshakes(): void {
    for (;;) {
      const r = this.records[this.pos];
      if (r?.type !== "message" || r.dir !== "to_server" || r.message.method !== "initialize") {
        return;
      }
      this.pos += 1;
      const res = this.records[this.pos];
      if (res?.type === "message" && res.dir === "to_client" && res.message.id === r.message.id) {
        this.pos += 1;
      }
    }
  }

  /** Sends records up to the next request, handling marks. */
  private async play(server: Transport): Promise<void> {
    for (;;) {
      const r = this.records[this.pos];
      if (r === undefined) return;
      if (r.type === "message" && r.dir === "to_server") return;
      this.pos += 1;
      if (r.type === "mark") {
        await new Promise((resolve) => setTimeout(resolve, 0));
        if (r.kind === "disconnect" || r.kind === "closed") {
          server.close(`recorded ${r.kind}`);
          return;
        }
        continue;
      }
      if (server !== this.transport || server.state !== "open") return;
      server.send(JSON.stringify(r.message));
    }
  }
}

function sortKeys(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(sortKeys);
  if (v !== null && typeof v === "object") {
    return Object.fromEntries(
      Object.entries(v as Record<string, unknown>)
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([k, x]) => [k, sortKeys(x)]),
    );
  }
  return v;
}

function describe(r: FixtureRecord | undefined): string {
  if (r === undefined) return "the end of the recording";
  if (r.type === "mark") return `mark ${r.name}`;
  return `${r.dir} ${String(r.message.method ?? r.message.id)}`;
}
