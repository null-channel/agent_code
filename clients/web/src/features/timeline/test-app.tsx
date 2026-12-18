// Test helper for the conversation's keys: one session with chosen turns and items, served
// by a scripted server and opened in the whole app (so the key engine is live). Not a test
// file itself.

import type {
  AnyItem,
  Capabilities,
  Project,
  Request,
  Session,
  SessionId,
  Turn,
} from "@agentcode/protocol";
import { screen } from "@testing-library/react";
import { FakeServer, type Received } from "../../test/fake-server";
import { renderApp, savedServer } from "../../test/render";
import { agentText, toolCall, turn, userText } from "./test-builders";

export const SID = "ses_keys" as SessionId;
const TS = "2026-01-01T00:00:00.000Z";

const CAPS = {
  commands: [],
  config: [],
  cost: "per_turn",
  fork: true,
  images: false,
  mcp_passthrough: false,
  permission_modes: [],
  plan: true,
  questions: true,
  rate_limits: false,
  reasoning: "full",
  resume: true,
  rewind: "none",
  steer: false,
} as unknown as Capabilities;

export interface Conversation {
  readonly turns: Turn[];
  readonly items: AnyItem[];
}

/** `n` turns, each a prompt, a tool call and `replies` agent messages. */
export function conversation(n: number, replies = 3, from = 0): Conversation {
  const turns: Turn[] = [];
  const items: AnyItem[] = [];
  for (let i = from; i < from + n; i++) {
    const t = turn(SID, i);
    turns.push(t);
    items.push(userText(t, `prompt ${i + 1}`));
    items.push(
      toolCall(t, "execute", [
        { type: "terminal", command: `make t${i + 1}`, output: `built ${i + 1}`, exit_code: 0 },
      ]),
    );
    for (let r = 0; r < replies; r++) items.push(agentText(t, `reply ${i + 1}.${r + 1}`));
  }
  return { turns, items };
}

export interface OpenedConversation {
  readonly server: FakeServer;
  readonly services: ReturnType<typeof renderApp>["services"];
  event(type: string, data: unknown): void;
  calls(method: string): unknown[];
}

/** Opens the app on the session. */
export async function openConversation(
  c: Conversation,
  options: {
    readonly hasOlder?: boolean;
    readonly requests?: Request[];
    readonly handler?: (req: Received) => unknown;
    readonly keysOff?: boolean;
    readonly tab?: string;
  } = {},
): Promise<OpenedConversation> {
  const session = {
    id: SID,
    project_id: "prj_0001",
    agent_id: "mock",
    archived: false,
    title: "Keys",
    status: "idle",
    workspace: { mode: "in_place", path: "/p" },
    config: {},
    capabilities: CAPS,
    usage: {},
    last_seq: 0,
    created_at: TS,
    updated_at: TS,
  } as unknown as Session;
  const project: Project = { id: "prj_0001", name: "p", root: "/p", git: false, created_at: TS };
  const server = new FakeServer();
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: [project] };
      case "agent/list":
        return { agents: [] };
      case "session/list":
        return { items: [{ ...session }] };
      case "session/subscribe":
        return {
          mode: "snapshot",
          has_older: options.hasOlder ?? false,
          in_flight: [],
          items: c.items,
          last_seq: 0,
          requests: options.requests ?? [],
          session,
          turns: c.turns,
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
  if (options.keysOff === true) window.localStorage.setItem("agentcode.web.keys.enabled", "off");
  window.location.hash = `#/s/${SID}${options.tab ? `/${options.tab}` : ""}`;
  const { services } = renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  await screen.findByRole("heading", { level: 1, name: "Keys" });
  let seq = 0;
  return {
    server,
    services,
    event(type, data) {
      seq += 1;
      server.event({ scope: "session", session_id: SID, seq, ts: TS, type, data });
    },
    calls(method) {
      return server.requests(method).map((r) => r.params);
    },
  };
}

/** The `data-keys-row` of the focused element's row, or null. */
export function cursorRow(): string | null {
  const el = document.activeElement?.closest("[data-keys-row]");
  return el?.getAttribute("data-keys-row") ?? null;
}

/** The text of the focused row. */
export function cursorText(): string {
  return document.activeElement?.closest("[data-keys-row]")?.textContent ?? "";
}
