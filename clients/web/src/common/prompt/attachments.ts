// Reading images the person pastes, drops or picks, within the prompt's size budget.

import { MAX_MESSAGE_BYTES } from "@agentcode/protocol";
import {
  base64Length,
  draftBytes,
  formatBytes,
  IMAGE_TYPES,
  PROMPT_BUDGET,
  readBase64,
} from "./blocks";
import type { Draft, ImageAttachment } from "./draft";

let counter = 0;

export interface ReadImagesResult {
  readonly added: ImageAttachment[];
  /** One line per file that was not attached, saying why. */
  readonly problems: string[];
}

/** True for a file this composer can attach as an image. */
export function isAttachableImage(file: { readonly type: string }): boolean {
  return IMAGE_TYPES.includes(file.type);
}

/**
 * Reads `files` as image attachments, in order, refusing those that are not images of an
 * accepted type and those that would take the prompt over the message size limit.
 */
export async function readImages(
  files: readonly File[],
  current: Draft,
): Promise<ReadImagesResult> {
  const added: ImageAttachment[] = [];
  const problems: string[] = [];
  let used = draftBytes(current);
  for (const file of files) {
    const name = file.name === "" ? "The pasted image" : file.name;
    if (!isAttachableImage(file)) {
      problems.push(`${name} is not a PNG, JPEG, GIF or WebP image.`);
      continue;
    }
    const cost = base64Length(file.size) + file.type.length + 48;
    if (used + cost > PROMPT_BUDGET) {
      problems.push(
        `${name} (${formatBytes(file.size)}) would make the prompt larger than the ` +
          `${formatBytes(MAX_MESSAGE_BYTES)} the server takes in one message.`,
      );
      continue;
    }
    try {
      const data = await readBase64(file);
      counter += 1;
      added.push({ id: `img_${counter}`, name, mediaType: file.type, data, size: file.size });
      used += cost;
    } catch (error) {
      problems.push(`${name} could not be read: ${error instanceof Error ? error.message : ""}`);
    }
  }
  return { added, problems };
}

/** A `data:` URL to preview one of the person's own images (never anything from an agent). */
export function previewUrl(image: ImageAttachment): string | null {
  return isAttachableImage({ type: image.mediaType })
    ? `data:${image.mediaType};base64,${image.data}`
    : null;
}

/** Takes pasted images and lets the editor insert any accompanying plain text. */
export function pastedImages(event: ClipboardEvent): File[] {
  const data = event.clipboardData;
  if (!data) return [];
  // Some clipboards expose the file only through their item list.
  const files = Array.from(data.files ?? []);
  if (files.length === 0) {
    for (const item of Array.from(data.items ?? [])) {
      if (item.kind !== "file") continue;
      const file = item.getAsFile();
      if (file !== null) files.push(file);
    }
  }
  const images = files.filter((file) => file.type.startsWith("image/"));
  if (images.length > 0 && data.getData("text/plain") === "") event.preventDefault();
  return images;
}
