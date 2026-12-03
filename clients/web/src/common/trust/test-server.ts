// Test helpers for trusting a project: a scripted server with one project that has its own
// configuration, one session in it, and answers for `project/config`, `project/trust` (which
// refuses a digest that no longer matches the files, as the server does) and `agent/list`.
// Not a test file itself.

import {
  type AgentInfo,
  type Capabilities,
  ERROR_CODES,
  type Project,
  type ProjectChangeReason,
  type ProjectConfigResult,
  type ProjectId,
  type Session,
  type SessionId,
} from "@agentcode/protocol";
import { FakeServer, INIT_RESULT, type Received, rpcError } from "../../test/fake-server";
import { renderApp, savedServer } from "../../test/render";

export const TS = "2026-01-01T00:00:00.000Z";
export const PROJECT_ID = "prj_0001" as ProjectId;
export const SESSION_ID = "ses_0001" as SessionId;

export const CAPS: Capabilities = {
  commands: [],
  config: [],
  cost: "none",
  fork: false,
  images: false,
  mcp_passthrough: false,
  permission_modes: [],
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

export function project(over: Partial<Project> = {}): Project {
  return {
    id: PROJECT_ID,
    name: "webapp",
    root: "/home/me/webapp",
    git: false,
    created_at: TS,
    local_config: true,
    ...over,
  };
}

export function agent(id: string, name: string, over: Partial<AgentInfo> = {}): AgentInfo {
  return {
    id,
    name,
    driver: "x",
    availability: "available",
    capabilities: CAPS,
    config: [],
    models: [],
    ...over,
  };
}

/** A plain preview: one config file, one agent with a command, one MCP server. */
export function preview(over: Partial<ProjectConfigResult> = {}): ProjectConfigResult {
  return {
    trusted: false,
    files: [{ path: ".agentcode/config.toml", kind: "config" }],
    agents: [
      {
        id: "reviewer",
        file: ".agentcode/config.toml",
        driver: "acp-like",
        command: ["/usr/bin/review-agent", "--fast"],
        permission_rules: false,
      },
    ],
    mcp_servers: [
      {
        name: "docs",
        file: ".agentcode/config.toml",
        transport: "http",
        url: "https://docs.example.test/mcp",
      },
    ],
    problems: [],
    ...over,
  };
}

export function session(over: Partial<Session> = {}): Session {
  return {
    id: SESSION_ID,
    project_id: PROJECT_ID,
    agent_id: "helper",
    archived: false,
    title: "Fix the tests",
    status: "idle",
    workspace: { mode: "in_place", path: "/home/me/webapp" },
    config: {},
    capabilities: CAPS,
    usage: {},
    last_seq: 0,
    created_at: TS,
    updated_at: TS,
    ...over,
  } as Session;
}

export interface TrustServerOptions {
  readonly project?: Project;
  readonly scopes?: ("read" | "operate" | "admin")[];
  /** `project/config` answers in turn; the last one repeats. */
  readonly previews?: ProjectConfigResult[];
  /**
   * The digest of the project's files as they are now. `project/trust` with another digest
   * fails with `conflict`. Default: the digest of the last preview served.
   */
  readonly digest?: string;
  readonly agents?: AgentInfo[];
  /** `agent/list` with a `project_id`. Default: `agents`. */
  readonly projectAgents?: AgentInfo[];
  readonly sessions?: Session[];
  /** Anything else; return `undefined` to fall through to `{}`. */
  readonly handler?: (req: Received, server: TrustServer) => unknown;
}

export class TrustServer extends FakeServer {
  project: Project;
  /** The files' digest now; undefined: the last preview served's. */
  digestNow: string | undefined;
  /** The digest of the last preview served. */
  lastDigest: string | undefined;
  constructor(initial: Project) {
    super();
    this.project = initial;
  }

  /** Sends `project.changed` for the project with these fields changed, and the reason. */
  changeProject(over: Partial<Project>, reason?: ProjectChangeReason): void {
    this.project = { ...this.project, ...over };
    this.event({
      scope: "server",
      ts: TS,
      type: "project.changed",
      data: {
        project: this.project,
        removed: false,
        ...(reason !== undefined ? { reason } : {}),
      },
    });
  }

  calls(method: string): Record<string, unknown>[] {
    return this.requests(method).map((r) => r.params);
  }
}

/** Starts the app at `hash` on a scripted server. */
export function startTrustApp(options: TrustServerOptions = {}, hash = "#/"): TrustServer {
  const server = new TrustServer(options.project ?? project());
  server.digestNow = options.digest;
  const scopes = options.scopes ?? ["read", "operate", "admin"];
  server.handshake = () => ({ ...INIT_RESULT, scopes });
  const sessions = options.sessions ?? [session()];
  let previews = 0;
  server.handler = (req) => {
    const own = options.handler?.(req, server);
    if (own !== undefined) return own;
    switch (req.method) {
      case "project/list":
        return { projects: [server.project] };
      case "agent/list":
        return {
          agents:
            req.params.project_id !== undefined
              ? (options.projectAgents ?? options.agents ?? [agent("helper", "Helper")])
              : (options.agents ?? [agent("helper", "Helper")]),
        };
      case "session/list":
        return { items: sessions };
      case "session/subscribe": {
        const found = sessions.find((x) => x.id === req.params.session_id) ?? sessions[0];
        return {
          mode: "snapshot",
          has_older: false,
          in_flight: [],
          items: [],
          last_seq: 0,
          requests: [],
          session: found,
          turns: [],
        };
      }
      case "project/config": {
        const list = options.previews ?? [preview()];
        const answer = list[Math.min(previews, list.length - 1)];
        previews += 1;
        server.lastDigest = answer?.digest;
        return answer;
      }
      case "project/trust": {
        const trusted = req.params.trusted === true;
        const digest = req.params.digest;
        const now = server.digestNow ?? server.lastDigest;
        if (trusted && typeof digest === "string" && digest !== now) {
          throw rpcError(
            ERROR_CODES.conflict,
            "the project's configuration changed since it was previewed",
          );
        }
        const changed = (server.project.trusted === true) !== trusted;
        server.project = { ...server.project, trusted };
        if (changed) {
          setTimeout(() => server.changeProject({}, trusted ? "trusted" : "untrusted"), 0);
        }
        return { project: server.project };
      }
      default:
        return {};
    }
  };
  window.location.hash = hash;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
  return server;
}

/** A promise that settles after pending microtasks and one macrotask. */
export function tick(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
