// Older histories recorded each child notification as a completed generic
// tool. Project those records for display without changing the session store.
// An interaction finishing says nothing about whether the child has finished.
import { type AnyItem, type Item, isKnownItem, type Turn } from "@agentcode/protocol";

type Call = Extract<Item, { kind: "tool_call" }>;
const cache = new WeakMap<readonly AnyItem[], { running: boolean; items: readonly AnyItem[] }>();

function object(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function activity(item: AnyItem) {
  if (!isKnownItem(item) || item.kind !== "tool_call" || item.tool.kind !== "other") return;
  const input = item.input;
  if (!object(input) || input.type !== "subAgentActivity") return;
  const { agentThreadId, agentPath, kind } = input;
  if (
    typeof agentThreadId !== "string" ||
    !agentThreadId ||
    typeof agentPath !== "string" ||
    !agentPath
  )
    return;
  if (kind !== "started" && kind !== "interacted" && kind !== "completed" && kind !== "interrupted")
    return;
  return { input, thread: agentThreadId, path: agentPath, kind };
}

/** Group activity markers within a single turn. Keep item IDs and original
 * inputs so requests, keyboard navigation and raw details remain available. */
export function withSubagentActivity(items: readonly AnyItem[], turn?: Turn): readonly AnyItem[] {
  const running = turn?.status === "running";
  const prev = cache.get(items);
  if (prev?.running === running) return prev.items;
  const result = items.some(activity) ? group(items, running) : items;
  cache.set(items, { running, items: result });
  return result;
}

function group(items: readonly AnyItem[], running: boolean) {
  const result = items.slice();
  const typed = new Set<string>();
  for (const item of items) {
    if (
      isKnownItem(item) &&
      item.kind === "tool_call" &&
      item.tool.kind === "subagent" &&
      object(item.input) &&
      typeof item.input.thread === "string"
    ) {
      typed.add(item.input.thread);
    }
  }
  const children = new Map<string, Call>();
  const prompts = new Map<string, string>();
  for (const [i, raw] of items.entries()) {
    if (!isKnownItem(raw) || raw.kind !== "tool_call" || raw.tool.kind !== "other") continue;
    const input = raw.input;
    if (object(input) && input.type === "collabAgentToolCall") {
      if (typeof input.prompt === "string" && Array.isArray(input.receiverThreadIds)) {
        for (const thread of input.receiverThreadIds) {
          if (typeof thread !== "string") continue;
          const child = children.get(thread);
          if (!child || child.completed_at) prompts.set(thread, input.prompt);
          else if (object(child.input) && !child.input.prompt) child.input.prompt = input.prompt;
        }
      }
      if (object(input.agentsStates)) {
        for (const [thread, state] of Object.entries(input.agentsStates)) {
          const child = children.get(thread);
          if (!child || !object(state)) continue;
          finish(child, raw, state.status);
          const text = state.message;
          if (
            typeof text === "string" &&
            text &&
            !child.content.some((c) => c.type === "text" && "text" in c && c.text === text)
          ) {
            child.content.push({ type: "text", text, truncated: false });
          }
        }
      }
      continue;
    }
    const marker = activity(raw);
    if (!marker || typed.has(marker.thread)) continue;
    const { thread, path, kind } = marker;
    let child = children.get(thread);
    if (!child || (kind === "started" && child.completed_at)) {
      child = {
        ...raw,
        tool: { ...raw.tool, kind: "subagent", title: path },
        input: { ...marker.input, agent: path, prompt: prompts.get(thread) },
        content: [...raw.content],
        status: running ? "in_progress" : "unknown",
      };
      delete child.completed_at;
      prompts.delete(thread);
      children.set(thread, child);
      result[i] = child;
    } else {
      const title =
        kind === "interacted"
          ? "Interaction"
          : kind === "started"
            ? "Started"
            : kind === "interrupted"
              ? "Interrupted"
              : "Completed";
      result[i] = { ...raw, parent_id: child.id, tool: { ...raw.tool, title } };
    }
    finish(child, raw, kind);
  }
  return result;
}

function finish(child: Call, record: Call, status: unknown) {
  if (child.completed_at) return;
  if (status === "completed") child.status = "completed";
  else if (status === "interrupted" || status === "shutdown") child.status = "cancelled";
  else if (status === "errored" || status === "notFound") child.status = "failed";
  else return;
  child.completed_at = record.completed_at ?? record.created_at;
}
