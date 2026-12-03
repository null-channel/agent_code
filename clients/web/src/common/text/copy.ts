// Copying text drawn with markers for its hidden characters (`Revealed`): what lands on the
// clipboard is the real characters, not the markers' labels. Each marker carries the
// characters it stands for in `data-raw`; the line numbers and other `aria-hidden` parts
// are left out. Used where the copied text is meant to be used as it is (a command line to
// paste into a shell), never where a person only reads it.

import type { ClipboardEvent } from "react";

/** The real text of a piece of the page drawn with markers. */
export function rawTextOf(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? "";
  if (node instanceof Element) {
    const raw = node.getAttribute("data-raw");
    if (raw !== null && node.hasAttribute("data-hidden-char")) return raw;
    if (node.getAttribute("aria-hidden") === "true") return "";
  }
  let out = "";
  for (const child of Array.from(node.childNodes)) out += rawTextOf(child);
  return out;
}

/**
 * A copy handler for an element showing a value with markers: when the selection lies
 * inside the element, the clipboard gets the real characters of what is selected. A
 * selection reaching outside it is left to the browser.
 */
export function copyRaw(e: ClipboardEvent<HTMLElement>): void {
  const selection = typeof window.getSelection === "function" ? window.getSelection() : null;
  if (selection === null || selection.rangeCount === 0 || selection.isCollapsed) return;
  const range = selection.getRangeAt(0);
  const host = e.currentTarget;
  if (!host.contains(range.commonAncestorContainer)) return;
  e.preventDefault();
  e.clipboardData.setData("text/plain", rawTextOf(range.cloneContents()));
}
