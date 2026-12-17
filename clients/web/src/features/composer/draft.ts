import type { Draft } from "../../common/prompt/draft";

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
