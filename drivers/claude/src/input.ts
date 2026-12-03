// User input for Claude: protocol content blocks lowered with the shared default rendering
// (text plus images), as an `SDKUserMessage` pushed into the streaming input.

import { invalidParams, lowerInput } from "@agentcode/driver-sdk";
import type { ContentBlock } from "@agentcode/protocol";
import type { SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";

type UserContent = Exclude<SDKUserMessage["message"]["content"], string>;
type ImageMediaType = "image/jpeg" | "image/png" | "image/gif" | "image/webp";
const IMAGE_TYPES: readonly string[] = ["image/jpeg", "image/png", "image/gif", "image/webp"];

/** A user message for `input`, tagged with `uuid` so results and transcripts can be matched. */
export function toUserMessage(input: readonly ContentBlock[], uuid: string): SDKUserMessage {
  const lowered = lowerInput(input);
  // Plain Messages API blocks; checked by shape here, typed by the cast below.
  const content: Record<string, unknown>[] = [];
  if (lowered.text.trim() !== "") content.push({ type: "text", text: lowered.text });
  for (const image of lowered.images) {
    if (!IMAGE_TYPES.includes(image.mediaType)) {
      throw invalidParams(`Claude does not take ${image.mediaType} images`);
    }
    content.push({
      type: "image",
      source: { type: "base64", media_type: image.mediaType as ImageMediaType, data: image.data },
    });
  }
  if (content.length === 0) throw invalidParams("the input is empty");
  return {
    type: "user",
    message: { role: "user", content: content as unknown as UserContent },
    parent_tool_use_id: null,
    uuid: uuid as SDKUserMessage["uuid"] & string,
    origin: { kind: "human" },
  };
}
