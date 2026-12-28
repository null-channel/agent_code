// Test helper: a scripted server that keeps projects and sessions and answers the methods
// that change them as the real server does (`project/update`, `project/reorder`,
// `session/update`), with the same events. Tests can make a method fail, or hold its answer
// to send it later. Given capabilities, it also keeps other computers (`machine/*`, with
// `machine.changed`) and makes projects (`project/create`, `project/add`).

import { projectOrder } from "@agentcode/client";
import type {
  AgentInfo,
  Capabilities,
  Machine,
  MachineId,
  Project,
  ProjectId,
  ServerCapabilities,
  Session,
  SessionId,
  SessionSummary,
} from "@agentcode/protocol";
import { FakeServer, type Received } from "../../test/fake-server";
import { renderApp, savedServer } from "../../test/render";

export const TS = "2026-01-01T00:00:00.000Z";

export const CAPS: Capabilities = {
  commands: [],
  config: [],
  cost: "none",
  fork: false,
  images: false,
  mcp_passthrough: false,
  permission_modes: ["ask"],
  plan: false,
  questions: false,
  rate_limits: false,
  reasoning: "none",
  resume: false,
  rewind: "none",
  steer: false,
  subagents: false,
  system_prompt: "none",
  usage: "none",
};

export const AGENT: AgentInfo = {
  id: "helper",
  name: "Helper",
  driver: "x",
  availability: "available",
  capabilities: CAPS,
  config: [],
  models: [],
};

export function project(id: string, name: string, extra: Partial<Project> = {}): Project {
  return {
    id: id as ProjectId,
    name,
    root: `/home/me/${name}`,
    git: true,
    created_at: TS,
    ...extra,
  };
}

export function summary(
  id: string,
  projectId: string,
  title: string,
  extra: Partial<SessionSummary> = {},
  minute = 0,
): SessionSummary {
  const ts = `2026-01-01T00:${String(minute).padStart(2, "0")}:00.000Z`;
  return {
    id: id as SessionId,
    project_id: projectId as ProjectId,
    agent_id: "helper",
    archived: false,
    status: "idle",
    title,
    created_at: ts,
    updated_at: ts,
    workspace: { mode: "in_place", path: "/home/me" },
    ...extra,
  };
}

function event(type: string, data: unknown) {
  return { scope: "server", ts: TS, type, data };
}

export interface WorldOptions {
  readonly scopes?: ("read" | "operate" | "admin")[];
  /** The server's capabilities in `initialize`; default: none of the optional ones. */
  readonly capabilities?: ServerCapabilities;
  /** The other computers it relays (`machine/list`). */
  readonly machines?: Machine[];
}

/** Another computer, connected unless `extra` says otherwise. */
export function machine(id: string, name: string, extra: Partial<Machine> = {}): Machine {
  return {
    id: id as MachineId,
    name,
    target: { ssh: { host: name } },
    status: "connected",
    created_at: TS,
    ...extra,
  };
}

export class World {
  readonly server = new FakeServer();
  projects: Project[];
  sessions: SessionSummary[];
  /** The agents `agent/list` answers with. */
  agents: AgentInfo[] = [AGENT];
  /** The other computers (`machine/list`). */
  machines: Machine[];
  /** Methods that fail: answered with this error instead. */
  readonly failing = new Map<string, { code: number; message: string; data?: unknown }>();
  /** Methods whose answers are held until `release`. */
  readonly holding = new Set<string>();
  private held: { req: Received; result: unknown }[] = [];
  private seqs = new Map<string, number>();

  constructor(projects: Project[], sessions: SessionSummary[], options: WorldOptions = {}) {
    this.projects = projects;
    this.sessions = sessions;
    this.machines = options.machines ?? [];
    if (options.scopes !== undefined || options.capabilities !== undefined) {
      const scopes = options.scopes ?? ["read", "operate", "admin"];
      const capabilities = options.capabilities ?? {
        workspace: { checkpoints: false, worktrees: false },
      };
      this.server.handshake = () => ({
        protocol: 1,
        server: { id: "srv_0001", name: "devbox", version: "0.1.0" },
        scopes,
        capabilities,
      });
    }
    this.server.handler = (req) => this.answer(req);
  }

  private fullSession(s: SessionSummary): Session {
    const capabilities = this.agents.find((agent) => agent.id === s.agent_id)?.capabilities ?? CAPS;
    return { ...s, capabilities, config: {}, usage: {}, last_seq: 0 } as Session;
  }

  /** Renders the app against this server. */
  render(): this {
    renderApp({ connectorFor: this.server.connectorFor, saved: [savedServer("act_good")] });
    return this;
  }

  calls(method: string): Record<string, unknown>[] {
    return this.server.requests(method).map((r) => r.params);
  }

  sorted(): Project[] {
    return [...this.projects].sort(projectOrder);
  }

  /** Sends the held answers, in order. */
  release(): void {
    const held = this.held;
    this.held = [];
    for (const h of held) this.server.send({ jsonrpc: "2.0", id: h.req.id, result: h.result });
  }

  /** Sends a server event. */
  emit(type: string, data: unknown): void {
    this.server.event(event(type, data));
  }

  /** Sends a session event to a subscribed session. */
  emitSession(sessionId: string, type: string, data: unknown): void {
    const seq = (this.seqs.get(sessionId) ?? 0) + 1;
    this.seqs.set(sessionId, seq);
    this.server.event({ scope: "session", session_id: sessionId, seq, ts: TS, type, data });
  }

  private answer(req: Received): unknown {
    const fail = this.failing.get(req.method);
    if (fail !== undefined) throw fail;
    const result = this.result(req);
    if (this.holding.has(req.method)) {
      this.held.push({ req, result });
      return undefined;
    }
    return result;
  }

  private result(req: Received): unknown {
    const p = req.params;
    switch (req.method) {
      case "project/list":
        return { projects: this.sorted() };
      case "agent/list":
        return { agents: this.agents };
      case "session/create": {
        const made = summary(
          `ses_new${this.sessions.length + 1}`,
          p.project_id as string,
          "",
          { agent_id: p.agent_id as string },
          30 + this.sessions.length,
        );
        const { title: _none, ...untitled } = made;
        const next = (
          typeof p.title === "string" ? { ...untitled, title: p.title } : untitled
        ) as SessionSummary;
        this.sessions.push(next);
        this.emit("session.changed", { session: next });
        return {
          session: this.fullSession(next),
        };
      }
      case "session/list": {
        const items = this.sessions.filter(
          (s) =>
            (p.include_archived === true || !s.archived) &&
            (p.project_id === undefined || s.project_id === p.project_id),
        );
        return { items };
      }
      case "session/subscribe": {
        const s = this.sessions.find((x) => x.id === p.session_id);
        if (s === undefined) throw { code: -32004, message: "no such session" };
        return {
          mode: "snapshot",
          has_older: false,
          in_flight: [],
          items: [],
          last_seq: this.seqs.get(s.id) ?? 0,
          requests: [],
          session: this.fullSession(s),
          turns: [],
        };
      }
      case "machine/list":
        return { machines: this.machines };
      case "machine/add": {
        const ssh = p.ssh as { host: string; command?: string };
        const made = machine(`mch_${this.machines.length + 1}`, (p.name as string) ?? ssh.host, {
          target: { ssh },
          status: "connecting",
        });
        this.machines.push(made);
        this.emit("machine.changed", { machine: made, removed: false });
        return { machine: made };
      }
      case "machine/remove": {
        const held = this.machines.find((m) => m.id === p.machine_id);
        if (held === undefined) throw { code: -32004, message: "no such machine" };
        this.machines = this.machines.filter((m) => m !== held);
        this.emit("machine.changed", { machine: held, removed: true });
        return {};
      }
      case "machine/connect": {
        const i = this.machines.findIndex((m) => m.id === p.machine_id);
        const held = this.machines[i];
        if (held === undefined) throw { code: -32004, message: "no such machine" };
        const { detail: _gone, ...rest } = held;
        const next: Machine = { ...rest, status: "connecting" };
        this.machines[i] = next;
        this.emit("machine.changed", { machine: next, removed: false });
        return { machine: next };
      }
      case "project/github_owners":
        return p.machine_id
          ? { login: "remote-user", organizations: ["remote-org"] }
          : { login: "alice", organizations: ["acme", "tools"] };
      case "project/browse":
        return { entries: [], truncated: false };
      case "project/create":
      case "project/add": {
        const url = typeof p.url === "string" ? p.url : null;
        const root =
          typeof p.root === "string"
            ? p.root
            : `${(p.directory as string | undefined) ?? "~/code"}/${
                (p.name as string | undefined) ??
                (url ?? "")
                  .replace(/\.git$/, "")
                  .split(/[/:]/)
                  .pop()
              }`;
        const name = (p.name as string | undefined) ?? root.split("/").pop() ?? root;
        const made = project(`prj_new${this.projects.length + 1}`, name, {
          root,
          git: p.repository !== "none",
          ...(typeof p.machine_id === "string" ? { machine_id: p.machine_id as MachineId } : {}),
          ...(url !== null ? { remote: { url, key: url } } : {}),
        });
        this.projects.push(made);
        this.emit("project.changed", { project: made, removed: false, reason: "added" });
        return { project: made };
      }
      case "project/update": {
        const i = this.projects.findIndex((x) => x.id === p.project_id);
        const held = this.projects[i];
        if (held === undefined) throw { code: -32004, message: "no such project" };
        const next = { ...held };
        if (p.archived === true) next.archived = true;
        else if (p.archived === false) delete next.archived;
        this.projects[i] = next;
        this.emit("project.changed", { project: next, removed: false, reason: "updated" });
        return { project: next };
      }
      case "project/reorder": {
        const ids = p.project_ids as string[];
        const rest = this.sorted().filter((x) => !ids.includes(x.id));
        const order = [...ids.map((id) => this.projects.find((x) => x.id === id)), ...rest];
        this.projects = order.map((x, position) => ({ ...(x as Project), position }));
        // One event per project, as the server sends them, before the answer.
        for (const x of this.projects) {
          this.emit("project.changed", { project: x, removed: false, reason: "reordered" });
        }
        return { projects: this.projects };
      }
      case "session/update": {
        const i = this.sessions.findIndex((x) => x.id === p.session_id);
        const held = this.sessions[i];
        if (held === undefined) throw { code: -32004, message: "no such session" };
        const patch: Record<string, unknown> = {};
        if (typeof p.title === "string") patch.title = p.title;
        if (typeof p.archived === "boolean") patch.archived = p.archived;
        const next = { ...held, ...patch } as SessionSummary;
        this.sessions[i] = next;
        this.emit("session.changed", { session: next });
        this.emitSession(next.id, "session.updated", patch);
        return {
          session: this.fullSession(next),
        };
      }
      default:
        return {};
    }
  }
}
