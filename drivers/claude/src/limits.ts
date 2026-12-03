// Size limits. One protocol message holds at most MAX_MESSAGE_BYTES (16 MiB), and an event that
// is larger is dropped on the wire, so the bridge fits tool call items and request text to a
// budget before sending them. It never shortens anything that fits: only inputs of megabytes
// (a huge file write) are cut, head and tail kept, and the text then says what is left out.

import { fitJson, jsonBytes, shortenText } from "@agentcode/driver-sdk";
import type { ToolCallItem, ToolContent } from "@agentcode/protocol";

/** The most a tool call item's body may take, in JSON bytes. */
export const ITEM_BUDGET = 8 * 1024 * 1024;

/** The most a request's description may take, in JSON bytes. */
export const DESCRIPTION_BUDGET = 4 * 1024 * 1024;

/** What a description says first when it had to be shortened. */
export const SHORTENED_NOTICE =
  "Note: this request is too large to send in full. Parts of it are not shown below; each " +
  "marked place says how much is missing. Do not approve what you cannot see.";

/** A tool call body that fits in one message; content blocks it shortened are `truncated`. */
export function fitToolBody(body: ToolCallItem): ToolCallItem {
  if (jsonBytes(body) <= ITEM_BUDGET) return body;
  const out: ToolCallItem = { ...body };
  if (body.input !== undefined) out.input = fitJson(body.input, ITEM_BUDGET / 4).value;
  const per = Math.floor(ITEM_BUDGET / 2 / Math.max(1, body.content.length));
  out.content = body.content.map((block) => fitBlock(block, per));
  if (jsonBytes(out) <= ITEM_BUDGET) return out;
  // Still too large: many small strings or blocks, which shortening each one cannot fit. An item
  // that is dropped on the wire would leave a request linked to nothing, so leave out what does
  // not fit and say so.
  const notes: string[] = [];
  if (out.input !== undefined && jsonBytes(out.input) > ITEM_BUDGET / 4) {
    delete out.input;
    notes.push("The tool's input is too large for one protocol message and is not shown here.");
  }
  const kept: ToolContent[] = [];
  let used = 0;
  for (const block of out.content) {
    const size = jsonBytes(block);
    if (used + size > ITEM_BUDGET / 2) break;
    kept.push(block);
    used += size;
  }
  const left = out.content.length - kept.length;
  if (left > 0) {
    notes.push(`${left} more blocks are not shown: too large for one protocol message.`);
  }
  if (notes.length > 0) kept.push({ type: "text", text: notes.join("\n"), truncated: true });
  out.content = kept;
  return out;
}

function fitBlock(block: ToolContent, budget: number): ToolContent {
  switch (block.type) {
    case "text": {
      const f = shortenText(block.text, budget);
      return f.shortened ? { ...block, text: f.text, truncated: true } : block;
    }
    case "diff": {
      const f = shortenText(block.unified, budget);
      return f.shortened ? { ...block, unified: f.text, truncated: true } : block;
    }
    case "terminal": {
      const command = shortenText(block.command, budget / 2);
      const output = shortenText(block.output, budget / 2);
      if (!command.shortened && !output.shortened) return block;
      return { ...block, command: command.text, output: output.text, truncated: true };
    }
    default:
      return block;
  }
}

/** A description that fits, starting with `SHORTENED_NOTICE` when it had to be shortened. */
export function fitDescription(text: string): string {
  const f = shortenText(text, DESCRIPTION_BUDGET);
  return f.shortened ? `${SHORTENED_NOTICE}\n${f.text}` : text;
}
