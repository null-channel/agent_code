// One delegated task in a driver's running turn. Execution stays in the
// driver. All events use the session emitter's ordinary lifecycle checks.
import type { DriverItem } from "@agentcode/protocol";
import type { SessionEmitter } from "./emitter.js";
import { SequenceError } from "./errors.js";

export interface SubagentTask {
  /** Unique invocation id, even when two children run the same agent. */
  id: string;
  agent: string;
  prompt: string;
  description?: string;
  /** Enclosing task or tool for nested delegation. */
  parentId?: string;
}

export function startSubagent(events: SessionEmitter, task: SubagentTask) {
  if (!events.alive || events.turnId === undefined) {
    throw new SequenceError("a subagent needs a running turn");
  }
  const { id, agent, prompt, description, parentId } = task;
  events.itemStarted({
    id,
    ...(parentId === undefined ? {} : { parent_id: parentId }),
    kind: "tool_call",
    tool: {
      kind: "subagent",
      name: "task",
      title: description ? `${agent}: ${description}` : agent,
    },
    input: { agent, prompt, description },
    status: "in_progress",
    content: [],
    locations: [],
  });
  return {
    id,
    /** Start a streaming step or send a finished one. Use the emitter for deltas. */
    step(item: DriverItem) {
      if (!events.openItem(id)) throw new SequenceError(`subagent ${id} is no longer running`);
      events.itemStarted({ ...item, parent_id: id });
    },
    /** Returns false if the turn or the child has already ended. */
    finish(status: "completed" | "failed" | "cancelled", result?: string): boolean {
      const item = events.openItem(id);
      if (!events.alive || item?.kind !== "tool_call") return false;
      events.itemCompleted({
        ...item,
        status,
        content:
          result === undefined
            ? item.content
            : [...item.content, { type: "text", text: result, truncated: false }],
      });
      return true;
    },
  };
}
