import type { DriverEvent } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { baseCapabilities } from "./capabilities.js";
import { SessionEmitter } from "./emitter.js";
import { DriverError, SequenceError } from "./errors.js";
import { checkEventSequence } from "./validate.js";

function make(caps = { ...baseCapabilities(), plan: true, questions: true }) {
  const events: DriverEvent[] = [];
  const emitter = new SessionEmitter((e) => events.push(e), caps);
  emitter.activate(() => ({ config: {} }));
  return { events, emitter };
}

describe("SessionEmitter", () => {
  it("holds events until activated and sends ready first", () => {
    const events: DriverEvent[] = [];
    const emitter = new SessionEmitter((e) => events.push(e));
    emitter.itemStarted({
      id: "n",
      status: "completed",
      kind: "notice",
      code: "other",
      level: "info",
      text: "hi",
    });
    expect(events).toEqual([]);
    emitter.activate(() => ({ config: { model: "m" }, resumeToken: "tok" }));
    expect(events.map((e) => e.type)).toEqual(["ready", "item_completed"]);
    expect(events[0]).toEqual({ type: "ready", config: { model: "m" }, resume_token: "tok" });
  });

  it("keeps a ready the driver sent itself", () => {
    const events: DriverEvent[] = [];
    const emitter = new SessionEmitter((e) => events.push(e));
    emitter.ready({ model: "x" });
    emitter.activate(() => ({ config: { model: "fallback" } }));
    expect(events).toEqual([{ type: "ready", config: { model: "x" } }]);
  });

  it("drops held events when discarded", () => {
    const events: DriverEvent[] = [];
    const emitter = new SessionEmitter((e) => events.push(e));
    emitter.ready({});
    emitter.discard();
    emitter.activate(() => ({ config: {} }));
    expect(events).toEqual([]);
  });

  it("completes stragglers and withdraws requests when a turn ends", () => {
    const { events, emitter } = make();
    emitter.startTurn("t1");
    emitter.itemStarted({ id: "m", status: "in_progress", kind: "agent_message", text: "" });
    emitter.itemDelta("m", "text", "hel");
    emitter.itemDelta("m", "text", "lo");
    emitter.itemStarted({
      id: "c",
      status: "in_progress",
      kind: "tool_call",
      tool: { kind: "execute", name: "Bash" },
      content: [{ type: "terminal", command: "ls", output: "", truncated: false }],
      locations: [],
    });
    emitter.itemDelta("c", "output", "a.txt\n");
    emitter.requestOpened({
      id: "r",
      liveness: "live",
      kind: "permission",
      permission: { title: "Run ls", options: [{ id: "y", kind: "allow_once", label: "Allow" }] },
    });
    emitter.completeTurn("interrupted");
    const tail = events.slice(-4);
    expect(tail[0]).toEqual({ type: "request_withdrawn", request_id: "r" });
    expect(tail[1]).toMatchObject({
      type: "item_completed",
      item: { id: "m", status: "cancelled", text: "hello" },
    });
    expect(tail[2]).toMatchObject({
      type: "item_completed",
      item: { id: "c", status: "cancelled", content: [{ output: "a.txt\n" }] },
    });
    expect(tail[3]).toEqual({ type: "turn_completed", turn_id: "t1", stop_reason: "interrupted" });
    expect(checkEventSequence(events)).toEqual([]);
  });

  it("completes stragglers as completed on end_turn", () => {
    const { events, emitter } = make();
    emitter.startTurn("t1");
    emitter.itemStarted({ id: "m", status: "in_progress", kind: "agent_message", text: "x" });
    emitter.completeTurn("end_turn");
    expect(events[3]).toMatchObject({ type: "item_completed", item: { status: "completed" } });
  });

  it("refuses a final status in an update", () => {
    const { emitter } = make();
    emitter.startTurn("t1");
    emitter.itemStarted({ id: "m", status: "in_progress", kind: "agent_message", text: "" });
    expect(() => emitter.itemUpdated("m", { status: "completed" })).toThrow(SequenceError);
    expect(() =>
      emitter.itemUpdated("m", { body: { kind: "reasoning", text: "", summarized: true } }),
    ).toThrow(SequenceError);
  });

  it("refuses deltas for items not in progress and channels that do not fit", () => {
    const { emitter } = make();
    emitter.startTurn("t1");
    expect(() => emitter.itemDelta("nope", "text", "x")).toThrow(SequenceError);
    emitter.itemStarted({ id: "m", status: "in_progress", kind: "agent_message", text: "" });
    expect(() => emitter.itemDelta("m", "output", "x")).toThrow(SequenceError);
  });

  it("refuses reused ids, unknown parents, user messages and a second running turn", () => {
    const { emitter } = make();
    emitter.startTurn("t1");
    expect(() => emitter.startTurn("t2")).toThrow(SequenceError);
    emitter.itemCompleted({ id: "a", status: "completed", kind: "agent_message", text: "" });
    expect(() =>
      emitter.itemStarted({ id: "a", status: "in_progress", kind: "agent_message", text: "" }),
    ).toThrow(SequenceError);
    expect(() =>
      emitter.itemStarted({
        id: "b",
        parent_id: "zz",
        status: "in_progress",
        kind: "agent_message",
        text: "",
      }),
    ).toThrow(SequenceError);
    expect(() =>
      emitter.itemStarted({ id: "u", status: "in_progress", kind: "user_message", content: [] }),
    ).toThrow(SequenceError);
    emitter.completeTurn("end_turn");
    expect(() => emitter.startTurn("t1")).toThrow(SequenceError);
  });

  it("checks capabilities", () => {
    const { emitter } = make(baseCapabilities());
    expect(() =>
      emitter.itemStarted({ id: "p", status: "in_progress", kind: "plan", entries: [] }),
    ).toThrow(SequenceError);
    expect(() => emitter.rateLimit({ status: "allowed" })).toThrow(SequenceError);
    expect(() =>
      emitter.requestOpened({
        id: "q",
        liveness: "live",
        kind: "question",
        question: { questions: [] },
      }),
    ).toThrow(SequenceError);
  });

  it("keeps accumulated text when an update leaves it empty", () => {
    const { events, emitter } = make();
    emitter.startTurn("t1");
    emitter.itemStarted({
      id: "c",
      status: "in_progress",
      kind: "tool_call",
      tool: { kind: "execute", name: "Bash" },
      content: [{ type: "terminal", command: "ls", output: "", truncated: false }],
      locations: [],
    });
    emitter.itemDelta("c", "output", "out");
    emitter.itemUpdated("c", {
      body: {
        kind: "tool_call",
        tool: { kind: "execute", name: "Bash", title: "List" },
        content: [{ type: "terminal", command: "ls", output: "", truncated: false }],
        locations: [],
      },
    });
    expect(emitter.openItem("c")).toMatchObject({
      tool: { title: "List" },
      content: [{ output: "out" }],
    });
    emitter.completeOpenItem("c", "failed");
    expect(events.at(-1)).toMatchObject({
      item: { status: "failed", content: [{ output: "out" }] },
    });
  });

  it("completes items started outside a turn before the next turn", () => {
    const { events, emitter } = make();
    emitter.itemStarted({ id: "m", status: "in_progress", kind: "agent_message", text: "late" });
    emitter.startTurn("t1");
    expect(events.map((e) => e.type)).toEqual([
      "ready",
      "item_started",
      "item_completed",
      "turn_started",
    ]);
  });

  it("strips server-measured usage fields", () => {
    const { events, emitter } = make();
    emitter.startTurn("t1");
    emitter.usage({ tokens: { input: 1 }, duration_ms: { total: 1, waiting: 0, working: 1 } });
    emitter.completeTurn("end_turn", {
      usage: { tokens: { input: 2 }, changes: { added: 1, files: 1, removed: 0 } },
    });
    expect(events[2]).toEqual({ type: "usage", usage: { tokens: { input: 1 } } });
    expect(events[3]).toMatchObject({ usage: { tokens: { input: 2 } } });
    expect((events[3] as { usage: object }).usage).not.toHaveProperty("changes");
  });

  it("sends nothing after fatal", () => {
    const { events, emitter } = make();
    emitter.startTurn("t1");
    emitter.fatal(new DriverError("crashed", "gone"));
    emitter.completeTurn("end_turn");
    emitter.usage({});
    expect(events.map((e) => e.type)).toEqual(["ready", "turn_started", "fatal"]);
    expect(events[2]).toEqual({ type: "fatal", error: { code: "crashed", message: "gone" } });
    expect(emitter.alive).toBe(false);
  });
});
