// The composer's draft: the text, the images attached and the files mentioned. Drafts are
// kept per session for as long as the page is open, so moving to another session (or tab)
// and back finds the prompt as it was left. Images stay in memory only.

import type { SessionId } from "@agentcode/protocol";

/** An image attached to the prompt, already read and encoded. */
export interface ImageAttachment {
  /** Local id, for keys and removal. */
  readonly id: string;
  /** The file's name, for display. */
  readonly name: string;
  /** One of `IMAGE_TYPES`. */
  readonly mediaType: string;
  /** Base64 (standard alphabet, padded). */
  readonly data: string;
  /** Decoded size in bytes. */
  readonly size: number;
}

export interface Draft {
  readonly text: string;
  readonly images: readonly ImageAttachment[];
  /** Paths chosen from `@` completion; sent as `file` blocks while `@path` is in the text. */
  readonly mentions: readonly string[];
}

export const EMPTY_DRAFT: Draft = { text: "", images: [], mentions: [] };

const drafts = new Map<SessionId, Draft>();

export function loadDraft(sessionId: SessionId): Draft {
  return drafts.get(sessionId) ?? EMPTY_DRAFT;
}

export function saveDraft(sessionId: SessionId, draft: Draft): void {
  if (isEmptyDraft(draft)) drafts.delete(sessionId);
  else drafts.set(sessionId, draft);
}

export function isEmptyDraft(draft: Draft): boolean {
  return draft.text.trim() === "" && draft.images.length === 0;
}

/**
 * `d` without what `sent` held: its text (what was typed after it while the send was out
 * stays; a draft changed in another way stays whole), its images, and the mentions the
 * remaining text no longer holds.
 */
export function withoutSent(d: Draft, sent: Draft): Draft {
  let text = d.text;
  if (d.text === sent.text) text = "";
  else if (sent.text !== "" && d.text.startsWith(sent.text)) {
    text = d.text.slice(sent.text.length).replace(/^[ \t]*\n?/, "");
  }
  return {
    text,
    images: d.images.filter((i) => !sent.images.includes(i)),
    mentions: d.mentions.filter((p) => !sent.mentions.includes(p) || text.includes(`@${p}`)),
  };
}

/** Removes a mentioned file: from the list, and its `@path` from the text. */
export function removeMention(d: Draft, path: string): Draft {
  const escaped = path.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const text = d.text.replace(new RegExp(`(^|\\s)@${escaped}(?: |(?=\\s)|$)`, "g"), "$1");
  return { ...d, text, mentions: d.mentions.filter((p) => p !== path) };
}

/** Removes every image and every mentioned file, as the attachment list's buttons do. */
export function withoutAttachments(d: Draft): Draft {
  let next: Draft = { ...d, images: [] };
  for (const path of d.mentions) next = removeMention(next, path);
  return next;
}

/** Forgets every draft (tests). */
export function clearDrafts(): void {
  drafts.clear();
}
