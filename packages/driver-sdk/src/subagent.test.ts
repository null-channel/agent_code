import type { DriverEvent } from "@agentcode/protocol";
import { expect, it } from "vitest";
import {
  baseCapabilities,
  checkEventSequence,
  SequenceError,
  SessionEmitter,
  startSubagent,
} from "./index.js";

const task = { id: "a", agent: "scout", prompt: "Find tests", description: "Search" };

it("tracks nested tasks and streaming steps with ordinary item events", () => {
  const events: DriverEvent[] = [];
  const emitter = new SessionEmitter((e) => events.push(e), {
    ...baseCapabilities(),
    subagents: true,
  });
  emitter.activate(() => ({ config: {} }));
  expect(() => startSubagent(emitter, task)).toThrow(SequenceError);
  emitter.startTurn("turn");
  const parent = startSubagent(emitter, task);
  const child = startSubagent(emitter, { ...task, id: "b", parentId: parent.id });
  expect(emitter.openItem("b")).toMatchObject({
    parent_id: "a",
    tool: { kind: "subagent", title: "scout: Search" },
  });
  child.step({ id: "step", kind: "agent_message", status: "in_progress", text: "" });
  emitter.itemDelta("step", "text", "Looking");
  expect(emitter.openItem("step")).toMatchObject({ parent_id: "b", text: "Looking" });
  emitter.completeOpenItem("step");
  child.finish("failed", "No tests");
  expect(events.at(-1)).toMatchObject({
    type: "item_completed",
    item: { parent_id: "a", status: "failed", content: [{ text: "No tests" }] },
  });
  expect(child.finish("completed")).toBe(false);
  emitter.completeTurn("interrupted");
  expect(parent.finish("completed")).toBe(false);
  expect(checkEventSequence(events)).toEqual([]);
});

it("respects the driver's capabilities", () => {
  const emitter = new SessionEmitter(() => {}, baseCapabilities());
  emitter.startTurn("turn");
  expect(() => startSubagent(emitter, task)).toThrow(/capability|subagents/);
});
