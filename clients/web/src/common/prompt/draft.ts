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

export function isEmptyDraft(draft: Draft): boolean {
  return draft.text.trim() === "" && draft.images.length === 0;
}
