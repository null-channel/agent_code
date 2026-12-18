// Test helpers for this feature: a scripted server holding one session (built from the
// recorded `revert` scenario's session, with capabilities and turns set per test), an
// interceptor that answers some calls in front of a recorded scenario, and turn builders.

import type { Connector, Transport } from "@agentcode/client";
import type {
  AgentInfo,
  Capabilities,
  FileDiff,
  InitializeResult,
  Machine,
  Project,
  Scope,
  Session,
  SessionSummary,
  Turn,
  TurnId,
  Usage,
} from "@agentcode/protocol";
import { FakeServer, INIT_RESULT, type Received } from "../../../test/fake-server";
import { loadTranscript } from "../../../test/fixtures";
import { ScenarioServer } from "../../../test/scenario-server";

/** The session the `revert` recording created: a mock agent with every capability. */
export function recordedSession(): Session {
  return new ScenarioServer(loadTranscript("revert")).session;
}

export function makeTurn(
  index: number,
  options: {
    readonly checkpoint?: boolean;
    readonly rewound?: boolean;
    readonly usage?: Usage;
    readonly status?: Turn["status"];
  } = {},
): Turn {
  const n = String(index + 1).padStart(4, "0");
  const turn: Turn = {
    id: `trn_${n}`,
    session_id: "ses_0001",
    index,
    status: options.status ?? "completed",
    started_at: `2026-01-01T00:0${index}:00.000Z`,
    usage: options.usage ?? {},
  };
  if (turn.status !== "running") {
    turn.completed_at = `2026-01-01T00:0${index}:30.000Z`;
    turn.stop_reason = "end_turn";
  }
  if (options.checkpoint !== false) {
    turn.checkpoint =
      turn.status === "running" ? { before: `cp${n}a` } : { before: `cp${n}a`, after: `cp${n}b` };
  }
  if (options.rewound === true) turn.rewound_at = "2026-01-01T00:09:00.000Z";
  return turn;
}

export interface SessionServerOptions {
  readonly workspace?: Session["workspace"];
  readonly checkpoints?: boolean;
  readonly scopes?: readonly Scope[];
  readonly capabilities?: Partial<Capabilities>;
  readonly turns?: readonly Turn[];
  readonly usage?: Usage;
  readonly agents?: readonly AgentInfo[];
  /** The handshake says the server can push (`workspace.push`). */
  readonly push?: boolean;
  readonly workflows?: boolean;
  readonly trusted?: boolean;
  /** The session's config. */
  readonly config?: Session["config"];
  /** The project is on this machine, which `machine/list` returns. */
  readonly machine?: Machine;
  /** Answers every other request; return undefined to stay silent. */
  readonly handle?: (req: Received) => unknown;
}

/** A scripted server with one project, one agent and one session. */
export function sessionServer(options: SessionServerOptions = {}) {
  const base = recordedSession();
  const session: Session = {
    ...base,
    workspace: options.workspace ?? base.workspace,
    title: "Review",
    usage: options.usage ?? {},
    capabilities: { ...base.capabilities, ...options.capabilities },
    ...(options.config !== undefined ? { config: options.config } : {}),
  };
  const init: InitializeResult = {
    ...INIT_RESULT,
    scopes: [...(options.scopes ?? ["read", "operate", "admin"])],
    capabilities: {
      workspace: {
        checkpoints: options.checkpoints ?? true,
        worktrees: false,
        ...(options.push === true ? { push: true } : {}),
      },
      ...(options.machine !== undefined ? { machines: true } : {}),
      ...(options.workflows ? { workflows: true, workflow_activity: true } : {}),
    },
  };
  const project: Project = {
    id: session.project_id,
    name: "project",
    ...(options.trusted ? { trusted: true } : {}),
    root: session.workspace.path,
    git: options.checkpoints ?? true,
    created_at: session.created_at,
    ...(options.machine !== undefined ? { machine_id: options.machine.id } : {}),
  };
  const agent: AgentInfo = {
    id: session.agent_id,
    name: "Mock Agent",
    driver: "mock",
    availability: "available",
    capabilities: session.capabilities,
    config: [],
    models: [],
  };
  const summary: SessionSummary = {
    id: session.id,
    project_id: session.project_id,
    agent_id: session.agent_id,
    archived: false,
    status: session.status,
    created_at: session.created_at,
    updated_at: session.updated_at,
    workspace: session.workspace,
    title: "Review",
  };
  const server = new FakeServer();
  server.handshake = () => init;
  server.handler = (req) => {
    switch (req.method) {
      case "server/subscribe":
      case "server/unsubscribe":
      case "session/unsubscribe":
        return {};
      case "project/list":
        return { projects: [project] };
      case "machine/list":
        return { machines: options.machine !== undefined ? [options.machine] : [] };
      case "agent/list":
        return { agents: options.agents ?? [agent] };
      case "session/list":
        return { items: [summary] };
      case "session/subscribe":
        return {
          mode: "snapshot",
          session,
          turns: options.turns ?? [],
          items: [],
          in_flight: [],
          requests: [],
          has_older: false,
          last_seq: 10,
        };
      default:
        return options.handle !== undefined ? options.handle(req) : {};
    }
  };
  return { server, session };
}

/** A hand-built diff with a rename, a deletion, a binary file and a modification. */
export const HAND_BUILT: readonly FileDiff[] = [
  {
    path: "src/lib.rs",
    change: "modified",
    added: 2,
    removed: 1,
    binary: false,
    unified:
      "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,4 @@\n pub fn answer() -> u32 {\n-    41\n+    42\n+    // the answer\n }\n",
  },
  {
    path: "src/new_name.rs",
    old_path: "src/old_name.rs",
    change: "renamed",
    added: 1,
    removed: 1,
    binary: false,
    unified:
      "diff --git a/src/old_name.rs b/src/new_name.rs\nsimilarity index 90%\nrename from src/old_name.rs\nrename to src/new_name.rs\n--- a/src/old_name.rs\n+++ b/src/new_name.rs\n@@ -10,2 +10,2 @@ fn helper() {\n-    old();\n+    new();\n }\n",
  },
  {
    path: "notes.txt",
    change: "deleted",
    added: 0,
    removed: 2,
    binary: false,
    unified:
      "diff --git a/notes.txt b/notes.txt\ndeleted file mode 100644\n--- a/notes.txt\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-first\n-second\n\\ No newline at end of file\n",
  },
  {
    path: "logo.png",
    change: "added",
    added: 0,
    removed: 0,
    binary: true,
    unified: "",
  },
];

/**
 * Wraps a connector so that requests `answer` returns a value for are answered here, in
 * front of the server; everything else passes through. For calls a recording does not have.
 */
export function intercept(
  connector: Connector,
  answer: (method: string, params: Record<string, unknown>) => unknown,
): Connector {
  return async () => {
    const inner: Transport = await connector();
    const listeners = new Set<(text: string) => void>();
    inner.onMessage((text) => {
      for (const l of listeners) l(text);
    });
    const wrapped: Transport = {
      get state() {
        return inner.state;
      },
      send(text: string) {
        const msg = JSON.parse(text) as {
          id?: unknown;
          method?: string;
          params?: Record<string, unknown>;
        };
        if (typeof msg.method === "string" && msg.id !== undefined) {
          const result = answer(msg.method, msg.params ?? {});
          if (result !== undefined) {
            const reply = JSON.stringify({ jsonrpc: "2.0", id: msg.id, result });
            queueMicrotask(() => {
              for (const l of listeners) l(reply);
            });
            return;
          }
        }
        inner.send(text);
      },
      onMessage(listener) {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
      onClose: (listener) => inner.onClose(listener),
      close: (reason) => inner.close(reason),
    };
    return wrapped;
  };
}

/** A turn id, typed. */
export const tid = (n: number): TurnId => `trn_${String(n).padStart(4, "0")}`;
