import { describe, expect, it } from "vitest";
import {
  type AnyEvent,
  type AnyItem,
  applyItemDelta,
  applyItemPatch,
  applySessionPatch,
  type Item,
  isFinalItemStatus,
  isKnownContentBlock,
  isKnownEvent,
  isKnownItem,
  isKnownResolution,
  isKnownTag,
  type Session,
  type SessionPatch,
} from "./index.js";

const ts = "2026-11-29T22:41:07.120Z";

const message: Item = {
  id: "itm_1",
  turn_id: "trn_1",
  status: "in_progress",
  created_at: ts,
  kind: "agent_message",
  text: "He",
};

const command: Item = {
  id: "itm_2",
  turn_id: "trn_1",
  parent_id: "itm_0",
  status: "in_progress",
  created_at: ts,
  kind: "tool_call",
  tool: { name: "bash", kind: "execute" },
  content: [
    { type: "terminal", command: "ls", output: "a\n", truncated: false },
    { type: "text", text: "note", truncated: false },
    { type: "terminal", command: "pwd", output: "", truncated: false },
  ],
  locations: [],
};

/** A renderer with a typed default branch, as client code is expected to write it. */
function render(item: AnyItem): string {
  if (!isKnownItem(item)) {
    return `unsupported item ${item.kind}`; // item: UnknownItem
  }
  switch (item.kind) {
    case "agent_message":
      return item.text;
    case "tool_call":
      return item.tool.name;
    default:
      return item.kind;
  }
}

describe("applyItemDelta", () => {
  it("appends text to messages and output to the last terminal block", () => {
    expect(applyItemDelta(message, "text", "llo")).toMatchObject({ text: "Hello" });
    const out = applyItemDelta(command, "output", "/home\n");
    expect(out?.kind === "tool_call" && out.content[2]).toMatchObject({ output: "/home\n" });
    expect(out?.kind === "tool_call" && out.content[0]).toMatchObject({ output: "a\n" });
    expect(message.kind === "agent_message" && message.text).toBe("He");
  });

  it("refuses a channel the item does not have", () => {
    expect(applyItemDelta(message, "output", "x")).toBeUndefined();
    expect(applyItemDelta(command, "text", "x")).toBeUndefined();
    expect(applyItemDelta(message, "future_channel", "x")).toBeUndefined();
    const noTerminal: Item = { ...command, content: [] };
    expect(applyItemDelta(noTerminal, "output", "x")).toBeUndefined();
  });
});

describe("applyItemPatch", () => {
  it("replaces the body and keeps the common fields", () => {
    const patched = applyItemPatch(command, {
      status: "completed",
      body: {
        kind: "tool_call",
        tool: { name: "bash", kind: "execute", title: "Run `ls`" },
        content: [],
        locations: [],
      },
    });
    expect(patched).toEqual({
      id: "itm_2",
      turn_id: "trn_1",
      parent_id: "itm_0",
      status: "completed",
      created_at: ts,
      kind: "tool_call",
      tool: { name: "bash", kind: "execute", title: "Run `ls`" },
      content: [],
      locations: [],
    });
  });

  it("changes only the status when there is no body", () => {
    expect(applyItemPatch(message, { status: "cancelled" })).toEqual({
      ...message,
      status: "cancelled",
    });
  });

  it("refuses a body of another kind", () => {
    expect(
      applyItemPatch(message, { body: { kind: "reasoning", text: "", summarized: false } }),
    ).toBeUndefined();
  });
});

describe("applySessionPatch", () => {
  const session: Session = {
    id: "ses_1",
    project_id: "prj_1",
    agent_id: "claude",
    status: "error",
    error: "driver crashed",
    archived: false,
    workspace: { mode: "in_place", path: "/p" },
    config: {},
    capabilities: {
      resume: false,
      steer: false,
      fork: false,
      rewind: "none",
      images: false,
      reasoning: "none",
      plan: false,
      questions: false,
      subagents: false,
      usage: "none",
      cost: "none",
      rate_limits: false,
      mcp_passthrough: false,
      system_prompt: "none",
      permission_modes: [],
      config: [],
      commands: [],
    },
    usage: {},
    last_seq: 4,
    created_at: ts,
    updated_at: ts,
  };

  it("replaces present members and drops the error when leaving `error`", () => {
    const next = applySessionPatch(session, { status: "idle", title: "Fixed" });
    expect(next.status).toBe("idle");
    expect(next.title).toBe("Fixed");
    expect(next.error).toBeUndefined();
    expect(session.error).toBe("driver crashed");
  });

  it("skips null members and ignores members it does not know", () => {
    const patch = JSON.parse(
      '{"title": null, "status": null, "archived": true, "hologram": {"x": 1}}',
    ) as SessionPatch;
    const next = applySessionPatch({ ...session, title: "Keep" }, patch);
    expect(next.title).toBe("Keep");
    expect(next.status).toBe("error");
    expect(next.error).toBe("driver crashed");
    expect(next.archived).toBe(true);
    expect("hologram" in next).toBe(false);
  });
});

describe("type guards", () => {
  it("separates known from unknown events with a typed envelope", () => {
    const known: AnyEvent = { scope: "session", ts, type: "sync.lost", data: {} };
    const future: AnyEvent = { scope: "session", seq: 9, ts, type: "hologram.projected" };
    expect(isKnownEvent(known)).toBe(true);
    expect(isKnownEvent(future)).toBe(false);
    if (!isKnownEvent(future)) {
      expect(future.seq).toBe(9);
    }
  });

  it("gives item renderers a typed default branch", () => {
    const video: AnyItem = {
      id: "itm_9",
      turn_id: "trn_1",
      status: "completed",
      created_at: ts,
      kind: "video",
      url: "file:///x.mp4",
    };
    expect(render(video)).toBe("unsupported item video");
    expect(render(message)).toBe("He");
  });

  it("knows content blocks, resolutions and arbitrary unions", () => {
    expect(isKnownContentBlock({ type: "text", text: "hi" })).toBe(true);
    expect(isKnownContentBlock({ type: "audio", seconds: 3 })).toBe(false);
    expect(isKnownResolution({ type: "declined" })).toBe(true);
    expect(isKnownResolution({ type: "delegated" })).toBe(false);
    expect(isKnownTag("McpServer", { transport: "sse" })).toBe(true);
    expect(isKnownTag("Workspace", { mode: 3 })).toBe(false);
  });

  it("treats unknown item statuses as not final", () => {
    expect(isFinalItemStatus("completed")).toBe(true);
    expect(isFinalItemStatus("in_progress")).toBe(false);
    expect(isFinalItemStatus("paused")).toBe(false);
  });
});
