// From a draft to the content blocks of `turn/start` and `turn/steer`, and the limits that
// keep a prompt under the protocol's message size.

import type { ContentBlock } from "@agentcode/protocol";
import { MAX_MESSAGE_BYTES } from "@agentcode/protocol";
import type { Draft, ImageAttachment } from "./draft";

/** Image types offered for attaching. Others are refused before reading. */
export const IMAGE_TYPES: readonly string[] = [
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
];

/**
 * Room kept for the JSON-RPC envelope, the method, the session id and the idempotency key.
 * Everything else in a prompt must fit in `MAX_MESSAGE_BYTES` minus this.
 */
const ENVELOPE_BYTES = 4096;

/** The most bytes a prompt's blocks may take, encoded. */
export const PROMPT_BUDGET = MAX_MESSAGE_BYTES - ENVELOPE_BYTES;

/** Length of the base64 encoding of `bytes` bytes. */
export function base64Length(bytes: number): number {
  return Math.ceil(bytes / 3) * 4;
}

/** True when `@path` stands as its own word in `text`. */
export function mentionsPath(text: string, path: string): boolean {
  const escaped = path.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(^|\\s)@${escaped}(?=$|\\s|[,;:!?)\\]]|\\.(\\s|$))`).test(text);
}

/**
 * The blocks for a draft: the text as typed (slash commands included, passed on unchanged),
 * a `file` block per mentioned path still written in the text, then the images.
 */
export function draftBlocks(draft: Draft): ContentBlock[] {
  const blocks: ContentBlock[] = [];
  const text = draft.text.trim();
  if (text !== "") blocks.push({ type: "text", text });
  const seen = new Set<string>();
  for (const path of draft.mentions) {
    if (seen.has(path) || !mentionsPath(text, path)) continue;
    seen.add(path);
    blocks.push({ type: "file", path });
  }
  for (const image of draft.images) blocks.push(imageBlock(image));
  return blocks;
}

function imageBlock(image: ImageAttachment): ContentBlock {
  // `size` is left out: the server sets it when it stores the image.
  return { type: "image", media_type: image.mediaType, data: image.data };
}

const encoder = new TextEncoder();

/** The encoded size of a list of blocks, as they would go on the wire. */
export function blocksBytes(blocks: readonly ContentBlock[]): number {
  return encoder.encode(JSON.stringify(blocks)).length;
}

/** The encoded size of a draft's blocks. */
export function draftBytes(draft: Draft): number {
  // Images are ASCII already; count them without building one huge string.
  const withoutImages = draftBlocks({ ...draft, images: [] });
  let total = blocksBytes(withoutImages);
  for (const image of draft.images) total += image.data.length + image.mediaType.length + 48;
  return total;
}

/** Formats a byte count for a person: `12 KB`, `3.4 MB`. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** The completion the caret is in: `@query` anywhere, or `/query` at the start of the prompt. */
export interface CompletionToken {
  readonly kind: "mention" | "command";
  /** The text after `@` or `/`. */
  readonly query: string;
  /** Where the token starts (the `@` or `/`). */
  readonly start: number;
  /** Where it ends (the caret). */
  readonly end: number;
}

/** Finds the completion token ending at `caret`, if any. */
export function completionAt(text: string, caret: number): CompletionToken | null {
  let start = caret;
  while (start > 0 && !/\s/.test(text[start - 1] ?? "")) start -= 1;
  const word = text.slice(start, caret);
  if (word.startsWith("@")) {
    return { kind: "mention", query: word.slice(1), start, end: caret };
  }
  if (word.startsWith("/") && start === 0) {
    return { kind: "command", query: word.slice(1), start, end: caret };
  }
  return null;
}

/** Reads a file as base64 (without the `data:` prefix). */
export function readBase64(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const comma = result.indexOf(",");
      resolve(comma === -1 ? "" : result.slice(comma + 1));
    };
    reader.onerror = () => reject(reader.error ?? new Error("the file could not be read"));
    reader.readAsDataURL(file);
  });
}
