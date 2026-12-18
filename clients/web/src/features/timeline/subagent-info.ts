import type { SubagentRun } from "@agentcode/client";

function fields(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
}

function text(value: unknown) {
  return typeof value === "string" && value.trim() ? value : undefined;
}

/** Keep the original assignment separate from the description and any
 * later messages. Missing child settings mustn't inherit the parent's. */
export function subagentInfo(item: SubagentRun["item"], fullInput?: unknown) {
  const input = fields(item.input);
  const details = fields(fields(fullInput).subagentDetails);
  const agent = text(input.agent) ?? text(input.name) ?? text(input.subagent_type);
  const prompt = text(input.prompt) ?? text(details.prompt);
  const description = text(input.description);
  const title = agent ?? description ?? item.tool.title ?? item.tool.name;
  return {
    title,
    agent,
    prompt,
    description,
    task: description ?? prompt,
    model: text(details.model) ?? text(input.model),
    effort:
      text(details.reasoningEffort) ?? text(input.reasoningEffort) ?? text(input.reasoning_effort),
    nickname: text(details.nickname) ?? text(input.agentNickname),
    role: text(details.role) ?? text(input.agentRole) ?? text(input.subagent_type),
    thread: text(input.thread) ?? text(input.agentThreadId),
    encrypted: details.promptEncrypted === true,
    updates: Array.isArray(details.updates)
      ? details.updates.filter((v): v is string => typeof v === "string")
      : [],
    result: text(details.result),
  };
}

export function isActivityMarker(input: unknown) {
  return fields(input).type === "subAgentActivity";
}
