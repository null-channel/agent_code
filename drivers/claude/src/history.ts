// Points in a Claude session's transcript, for fork and rewind. Turn ids are the uuids the bridge
// gives each prompt it sends, and Claude records them in the transcript, so a turn can be found
// again after a restart. The transcript is read through the SDK's own session helpers.
//
// A prompt steered into a running turn gets a uuid derived from the turn's id (`steerId`), so a
// fork at a turn can tell the turn's own steered prompts from the next turn's prompt, after a
// restart too.

import { createHash } from "node:crypto";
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

/**
 * The uuid of the `n`th prompt (from 1) steered into turn `turnId`: a version 8 UUID made from
 * the SHA-256 of the two, so it can be computed again from the turn id alone.
 */
export function steerId(turnId: string, n: number): string {
  const hex = createHash("sha256").update(`agentcode-steer:${turnId}:${n}`).digest("hex");
  const variant = ((Number.parseInt(hex[16] ?? "0", 16) & 0x3) | 0x8).toString(16);
  return [
    hex.slice(0, 8),
    hex.slice(8, 12),
    `8${hex.slice(13, 16)}`,
    `${variant}${hex.slice(17, 20)}`,
    hex.slice(20, 32),
  ].join("-");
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
  // The turn goes on through its own steered prompts, up to the next turn's prompt.
  const later = messages.filter((m, i) => i > index && isPrompt(m)).length;
  const steers = new Set(Array.from({ length: later }, (_, k) => steerId(at, k + 1)));
  const next = messages.findIndex((m, i) => i > index && isPrompt(m) && !steers.has(m.uuid));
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
