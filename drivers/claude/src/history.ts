// Points in a Claude session's transcript, for fork and rewind. Turn ids are the uuids the bridge
// gives each prompt it sends, and Claude records them in the transcript, so a turn can be found
// again after a restart. The transcript is read through the SDK's own session helpers.

import { invalidState, notFound } from "@agentcode/driver-sdk";
import type { SessionMessage } from "@anthropic-ai/claude-agent-sdk";
import type { ClaudeSdk } from "./sdk.js";

/** True for a prompt the person sent (not a tool result, not a subagent's message). */
function isPrompt(m: SessionMessage): boolean {
  if (m.type !== "user" || m.parent_tool_use_id !== null) return false;
  const content = (m.message as { content?: unknown } | null)?.content;
  if (typeof content === "string") return true;
  if (!Array.isArray(content)) return false;
  return content.some((b) => (b as { type?: unknown }).type !== "tool_result");
}

async function load(sdk: ClaudeSdk, sessionId: string, cwd: string, system: boolean) {
  const messages = await sdk.getSessionMessages(sessionId, {
    dir: cwd,
    includeSystemMessages: system,
  });
  return messages;
}

/**
 * The last message of turn `at`, for a fork that holds that turn and everything before it.
 * `undefined` means the whole conversation (`at` is absent or the latest turn).
 */
export async function forkPoint(
  sdk: ClaudeSdk,
  sessionId: string,
  cwd: string,
  at: string | undefined,
): Promise<string | undefined> {
  if (at === undefined) return undefined;
  const messages = await load(sdk, sessionId, cwd, false);
  const index = messages.findIndex((m) => m.uuid === at);
  if (index < 0) throw notFound(`turn ${at} is not in the conversation`);
  const next = messages.findIndex((m, i) => i > index && isPrompt(m));
  if (next < 0) return undefined;
  return messages[next - 1]?.uuid;
}

/** The entry just before turn `to`'s prompt, to resume the conversation at. */
export async function rewindPoint(
  sdk: ClaudeSdk,
  sessionId: string,
  cwd: string,
  to: string,
): Promise<string> {
  const messages = await load(sdk, sessionId, cwd, true);
  const index = messages.findIndex((m) => m.uuid === to);
  if (index < 0) throw notFound(`turn ${to} is not in the conversation`);
  const before = messages[index - 1];
  if (before === undefined) {
    throw invalidState(
      "the Claude agent cannot rewind to before the first turn; start a new session instead",
    );
  }
  return before.uuid;
}
