import { describe, expect, expectTypeOf, it } from "vitest";
import {
  CLIENT_METHODS,
  type ClientParams,
  type ClientResult,
  type ContentBlock,
  DRIVER_METHODS,
  type DriverEvent,
  ERROR_CODES,
  EVENTS,
  type Event,
  type Item,
  PROTOCOL_VERSION,
  type Request,
  type SessionEvents,
  type SessionSubscribeResult,
  type ToolKind,
} from "./index.js";

/** Renders an item by narrowing on its `kind`; a broken generator fails typecheck here. */
function describeItem(item: Item): string {
  switch (item.kind) {
    case "user_message":
      return `user: ${item.content.length} blocks`;
    case "agent_message":
      return `agent: ${item.text}`;
    case "reasoning":
      return `reasoning (summarized: ${item.summarized})`;
    case "tool_call":
      return `${item.tool.kind}: ${item.tool.title ?? item.tool.name}`;
    case "plan":
      return `plan: ${item.entries.length} steps`;
    case "notice":
      return `${item.level}: ${item.text}`;
    default:
      return "unknown item";
  }
}

/** Narrows an event on `type` and reads its typed `data`. */
function eventSummary(event: Event): string {
  switch (event.type) {
    case "item.delta":
      return `${event.data.item_id} +${event.data.text.length} on ${event.data.channel}`;
    case "turn.completed":
      return `turn ${event.data.turn.id} ${event.data.turn.stop_reason ?? "?"}`;
    case "session.created":
      return `new session ${event.data.session.id}`;
    default:
      return event.type;
  }
}

const ts = "2026-11-29T22:41:07.120Z";

const toolCall: Item = {
  id: "itm_1",
  turn_id: "trn_1",
  kind: "tool_call",
  status: "completed",
  created_at: ts,
  completed_at: ts,
  tool: { name: "bash", kind: "execute", title: "Run `cargo test`" },
  input: { command: "cargo test" },
  content: [
    { type: "terminal", command: "cargo test", output: "ok\n", exit_code: 0, truncated: false },
  ],
  locations: [],
};

const prompt: ContentBlock[] = [
  { type: "text", text: "why does retry_test flake?" },
  { type: "file", path: "src/retry.rs", range: { start_line: 1, end_line: 40 } },
];

const delta: Event = {
  scope: "session",
  session_id: "ses_1",
  ts,
  type: "item.delta",
  data: { item_id: "itm_1", channel: "output", text: "running 3 tests\n" },
};

const permission: Request = {
  id: "req_1",
  session_id: "ses_1",
  turn_id: "trn_1",
  item_id: "itm_1",
  kind: "permission",
  liveness: "live",
  status: "open",
  created_at: ts,
  permission: {
    title: "Run `cargo test -p ac-store`",
    options: [
      { id: "o1", label: "Allow once", kind: "allow_once" },
      { id: "o4", label: "Deny", kind: "deny" },
    ],
  },
};

const respond: ClientParams<"request/respond"> = {
  session_id: "ses_1",
  request_id: "req_1",
  resolution: { type: "option", option_id: "o1" },
};

// Defaulted params fields are optional, so these need nothing more.
const listAll: ClientParams<"session/list"> = {};
const hello: ClientParams<"initialize"> = {
  protocol: PROTOCOL_VERSION,
  client: { name: "agentcode.nvim", version: "0.1.0", kind: "editor" },
};

const driverEvent: DriverEvent = {
  type: "item_delta",
  item_id: "local-7",
  channel: "text",
  text: "Hello",
};

// A generator that loosened the types (to `unknown` or `any`) would make these compile,
// and `@ts-expect-error` then fails typecheck.
// @ts-expect-error a session id is not a turn id
const wrongId: ClientParams<"turn/start">["session_id"] = "trn_1";
// @ts-expect-error an agent_message item needs `text`
const wrongItem: Item = { ...toolCall, kind: "agent_message", tool: undefined };
const wrongEvent: Event = {
  scope: "session",
  ts,
  type: "item.delta",
  // @ts-expect-error item.delta data needs `channel`
  data: { item_id: "itm_1", text: "x" },
};

describe("generated protocol types", () => {
  it("narrows items by kind", () => {
    expect(describeItem(toolCall)).toBe("execute: Run `cargo test`");
  });

  it("narrows events by type", () => {
    expect(eventSummary(delta)).toBe("itm_1 +16 on output");
  });

  it("accepts unknown open enum values while keeping known ones", () => {
    const future: ToolKind = "teleport";
    const known: ToolKind = "read";
    expect([future, known]).toEqual(["teleport", "read"]);
  });

  it("types method results and event data", () => {
    expectTypeOf<ClientResult<"turn/start">["turn_id"]>().toEqualTypeOf<`trn_${string}`>();
    expectTypeOf<SessionEvents["item.delta"]["text"]>().toEqualTypeOf<string>();
    const sub: SessionSubscribeResult = {
      mode: "replay",
      events: [delta],
      in_flight: [],
      last_seq: 413,
    };
    expect(sub.mode === "replay" ? sub.events.length : 0).toBe(1);
  });

  it("exports the tables as data", () => {
    expect(PROTOCOL_VERSION).toBe(1);
    expect(ERROR_CODES.unsupported).toBe(-32005);
    expect(CLIENT_METHODS.find((m) => m.name === "initialize")?.scope).toBe("none");
    expect(DRIVER_METHODS.some((m) => m.name === "session/open")).toBe(true);
    expect(EVENTS.find((e) => e.name === "item.delta")?.durability).toBe("ephemeral");
  });

  it("builds the other examples", () => {
    expect(prompt).toHaveLength(2);
    expect(permission.kind).toBe("permission");
    expect(respond.request_id).toBe("req_1");
    expect(driverEvent.type).toBe("item_delta");
    expect([wrongId, wrongItem, wrongEvent]).toHaveLength(3);
    expect(Object.keys(listAll)).toHaveLength(0);
    expect(hello.capabilities).toBeUndefined();
  });
});
