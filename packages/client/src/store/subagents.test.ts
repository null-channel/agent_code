import type { AnyItem, Request, SessionId, Turn } from "@agentcode/protocol";
import { expect, it } from "vitest";
import { emptyView } from "./session-view.js";
import { subagentRuns } from "./subagents.js";

function call(id: string, parent_id?: string, kind = "subagent") {
  return { id, parent_id, kind: "tool_call", tool: { kind, name: "custom" } } as AnyItem;
}

it("groups by invocation through nested tools and only uses this session's active history", () => {
  const view = emptyView("ses_1" as SessionId);
  const turn = { id: "trn_1" } as unknown as Turn;
  const a = call("a");
  const tool = call("tool", "a", "read");
  const b = call("b", "tool");
  const step = call("itm_step", "b", "execute");
  const c = call("c");
  const partial = { ...view, turns: [{ turn, items: [b, step, c] }] };
  expect(subagentRuns(partial)[0]?.parent).toBeUndefined();
  const complete = {
    ...partial,
    openRequests: [{ item_id: "itm_step" } as unknown as Request],
    turns: [
      { turn: { ...turn, rewound_at: "2026-10-10" }, items: [call("old")] },
      { turn, items: [a, tool, b, step, c] },
    ],
  };
  expect(subagentRuns(complete)).toEqual([
    { item: a, turn, parent: undefined, steps: [tool, b, step], needsAnswer: true },
    { item: b, turn, parent: a, steps: [step], needsAnswer: true },
    { item: c, turn, parent: undefined, steps: [], needsAnswer: false },
  ]);
  expect(subagentRuns({ ...complete, openRequests: [] }).every((r) => !r.needsAnswer)).toBe(true);
  expect(subagentRuns(view)).toEqual([]);
});

function generic(id: string, input: unknown) {
  return {
    ...call(id, undefined, "other"),
    status: "completed",
    created_at: "2026-10-10",
    completed_at: "2026-10-10",
    input,
    content: [],
  } as AnyItem;
}
function marker(id: string, kind: string) {
  return generic(id, {
    type: "subAgentActivity",
    agentThreadId: "one",
    agentPath: "/root/client",
    kind,
  });
}

it("groups historical activity per invocation, using child states and preserving original records", () => {
  const view = emptyView("ses_1" as SessionId);
  const turn = { id: "trn_1", status: "running" } as unknown as Turn;
  const spawn = generic("spawn", {
    type: "collabAgentToolCall",
    receiverThreadIds: ["one"],
    prompt: "Read tests",
  });
  const wait = generic("wait", {
    type: "collabAgentToolCall",
    agentsStates: { one: { status: "errored", message: "Missing path" } },
  });
  const start = marker("a", "started");
  const items = [
    spawn,
    start,
    marker("b", "interacted"),
    wait,
    marker("c", "started"),
    marker("d", "interrupted"),
  ];
  const runs = subagentRuns({ ...view, turns: [{ turn, items }] });
  expect(runs.map((r) => [r.item.id, r.item.status, r.steps.map((s) => s.id)])).toEqual([
    ["a", "failed", ["b"]],
    ["c", "cancelled", ["d"]],
  ]);
  expect(runs[0]?.item.input).toMatchObject({ prompt: "Read tests" });
  expect(runs[0]?.item.content).toEqual([{ type: "text", text: "Missing path", truncated: false }]);
  expect(runs[1]?.item.input).not.toHaveProperty("prompt", "Read tests");
  expect(start).toEqual(marker("a", "started"));
});

it("does not infer success from a finished turn or double-count typed runs", () => {
  const view = emptyView("ses_1" as SessionId);
  const turn = { id: "trn_1", status: "running" } as unknown as Turn;
  const items = [
    marker("a", "interacted"),
    generic("bad", { type: "subAgentActivity", kind: "started" }),
  ];
  const runs = (t: Turn, list = items) =>
    subagentRuns({ ...view, turns: [{ turn: t, items: list }] });
  expect(runs(turn).map((r) => r.item.status)).toEqual(["in_progress"]);
  expect(runs({ ...turn, status: "completed" }).map((r) => r.item.status)).toEqual(["unknown"]);
  const typed = { ...call("typed"), input: { thread: "one" } } as AnyItem;
  expect(runs(turn, [...items, typed]).map((r) => r.item)).toEqual([typed]);
});
