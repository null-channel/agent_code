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
