// Test helpers for this feature: a scripted server holding one session with chosen
// capabilities, turns and requests, opened in the whole app. Not a test file itself.

import type {
  AgentInfo,
  Capabilities,
  Item,
  Project,
  Request,
  Session,
  SessionConfig,
  Turn,
} from "@agentcode/protocol";
import { screen } from "@testing-library/react";
import { FakeServer, type Received } from "../../test/fake-server";
import { type RenderedApp, renderApp, savedServer } from "../../test/render";
import { resetRequestState } from "./request-state";

export const SESSION_ID = "ses_0001" as const;
export const TURN_ID = "trn_0001" as const;
const TS = "2026-01-01T00:00:00.000Z";

/** The mock agent's capabilities, as in the recorded fixtures. */
export const CAPS: Capabilities = {
  commands: [{ name: "compact", description: "Pretend to compact the context." }],
  config: [
    {
      key: "model",
      kind: "select",
      label: "Model",
      default: "mock-small",
      choices: [
        { label: "Mock Small", value: "mock-small" },
        { label: "Mock Large", value: "mock-large" },
      ],
    },
    {
      key: "effort",
      kind: "select",
      label: "Effort",
      default: "low",
      choices: [
        { label: "Low", value: "low" },
        { label: "High", value: "high" },
      ],
    },
    { key: "verbose", kind: "boolean", label: "Verbose", default: false },
  ],
  cost: "per_turn",
  fork: true,
  images: true,
  mcp_passthrough: true,
  permission_modes: ["ask", "accept_edits", "plan", "auto", "full_access"],
  plan: true,
  questions: true,
  rate_limits: true,
  reasoning: "full",
  resume: true,
  rewind: "conversation",
  steer: true,
  subagents: true,
  system_prompt: "append",
  usage: "per_model",
};

/** Capabilities that offer nothing optional. */
export const BARE_CAPS: Capabilities = {
  ...CAPS,
  commands: [],
  config: [],
  images: false,
  permission_modes: [],
  steer: false,
};

export function runningTurn(): Turn {
  return {
    id: TURN_ID,
    index: 0,
    session_id: SESSION_ID,
    started_at: TS,
    status: "running",
    usage: {},
  };
}

export function toolCall(): Item {
  return {
    id: "itm_0002",
    turn_id: TURN_ID,
    kind: "tool_call",
    status: "in_progress",
    created_at: TS,
    tool: { kind: "execute", name: "bash", title: "Run `rm -rf build`" },
    content: [{ type: "terminal", command: "rm -rf build", output: "", truncated: false }],
    locations: [],
  } as Item;
}

/** A permission request like the recorded one, with `options` replaceable. */
export function permissionRequest(over: Partial<Request> & Record<string, unknown> = {}): Request {
  return {
    id: "req_0001",
    session_id: SESSION_ID,
    turn_id: TURN_ID,
    item_id: "itm_0002",
    kind: "permission",
    liveness: "live",
    status: "open",
    created_at: TS,
    permission: {
      title: "Run `rm -rf build`",
      description: "Deletes the build directory.",
      options: [
        { id: "allow", kind: "allow_once", label: "Allow once" },
        { id: "always", kind: "allow_always", label: "Always allow" },
        { id: "deny", kind: "deny", label: "Deny" },
      ],
    },
    ...over,
  } as Request;
}

export interface OpenOptions {
  readonly usage?: Session["usage"];
  readonly rateLimit?: Session["rate_limit"];
  readonly caps?: Capabilities;
  readonly config?: SessionConfig;
  readonly turns?: Turn[];
  readonly inFlight?: Item[];
  readonly requests?: Request[];
  readonly scopes?: ("read" | "operate" | "admin")[];
  /** Answers every session call; return `undefined` to stay silent, throw to fail. */
  readonly handler?: (req: Received) => unknown;
  /** Opens with the Vim keys switched off (Settings > Keyboard), as before them. */
  readonly keysOff?: boolean;
  /** A server with checkpoints, so the session has its Changes and Usage tabs. */
  readonly checkpoints?: boolean;
  /** Items held for the turns. */
  readonly items?: Item[];
}

export interface OpenSession {
  readonly server: FakeServer;
  /** The app's services (its key engine, to switch the Vim keys while it runs). */
  readonly services: RenderedApp["services"];
  readonly session: Session;
  /** Sends a session event with the next `seq`. */
  event(type: string, data: unknown): void;
  /** The params of every request with this method. */
  calls(method: string): Record<string, unknown>[];
}

/** Resets this feature's page-lifetime state; call in `beforeEach`. */
export function resetComposerState(): void {
  resetRequestState();
}

/** Opens the app on one session served by a scripted server. */
export async function openSession(options: OpenOptions = {}): Promise<OpenSession> {
  const session: Session = {
    id: SESSION_ID,
    project_id: "prj_0001",
    agent_id: "mock",
    archived: false,
    title: "Composer",
    status: (options.requests ?? []).some((r) => r.status === "open")
      ? "waiting"
      : (options.turns ?? []).some((t) => t.status === "running")
        ? "running"
        : "idle",
    workspace: { mode: "in_place", path: "/home/user/project" },
    config: options.config ?? { model: "mock-small" },
    capabilities: options.caps ?? CAPS,
    usage: options.usage ?? {},
    ...(options.rateLimit ? { rate_limit: options.rateLimit } : {}),
    last_seq: 0,
    created_at: TS,
    updated_at: TS,
  } as Session;
  const project: Project = {
    id: "prj_0001",
    name: "project",
    root: "/home/user/project",
    git: false,
    created_at: TS,
  };
  const agent: AgentInfo = {
    id: "mock",
    name: "Mock Agent",
    driver: "mock",
    availability: "available",
    capabilities: session.capabilities,
    config: [],
    models: [],
  };
  const server = new FakeServer();
  if (options.scopes !== undefined || options.checkpoints === true) {
    const scopes = options.scopes ?? ["read", "operate", "admin"];
    const checkpoints = options.checkpoints === true;
    server.handshake = () => ({
      protocol: 1,
      server: { id: "srv_0001", name: "devbox", version: "0.1.0" },
      scopes,
      capabilities: { workspace: { checkpoints, worktrees: false } },
    });
  }
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: [project] };
      case "agent/list":
        return { agents: [agent] };
      case "session/list":
        return { items: [{ ...session }] };
      case "session/subscribe":
        return {
          mode: "snapshot",
          has_older: false,
          in_flight: options.inFlight ?? [],
          items: options.items ?? [],
          last_seq: 0,
          requests: options.requests ?? [],
          session,
          turns: options.turns ?? [],
        };
      case "server/subscribe":
      case "server/unsubscribe":
      case "session/unsubscribe":
      case "ping":
        return {};
      default:
        return options.handler !== undefined ? options.handler(req) : {};
    }
  };
  let seq = 0;
  if (options.keysOff === true) window.localStorage.setItem("agentcode.web.keys.enabled", "off");
  window.location.hash = `#/s/${SESSION_ID}`;
  const { services } = renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  await screen.findByRole("heading", { level: 1, name: "Composer" });
  return {
    server,
    services,
    session,
    event(type, data) {
      seq += 1;
      server.event({ scope: "session", session_id: SESSION_ID, seq, ts: TS, type, data });
    },
    calls(method) {
      return server.requests(method).map((r) => r.params);
    },
  };
}

/** A promise that settles after pending microtasks and one macrotask. */
export function tick(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
