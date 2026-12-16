// The conversation's keys and commands (docs/keyboard.md 3.3), as the help lists them. Bound
// by useConversationKeys.ts.

import { defineKeys } from "../../common/hooks/keys";

export const CONVERSATION_KEYS = defineKeys({
  section: "Conversation",
  keys: {
    "]]": "Next turn",
    "[[": "Previous turn (the start of this one first)",
    G: "The last item, then follow the reply as it streams; 12G goes to turn 12",
    "<CR>": "Open or close the row: a tool call's details, the reasoning, an undone turn's items",
    za: "Open or close the row",
    zo: "Open the row",
    zc: "Close the row",
    zR: "Open every row",
    zM: "Close every row",
    gO: "Load older items",
    gd: "The changes of the row's turn",
    gx: "Open the row's link; with several, choose one by its label",
    yy: "Copy the item: a message as written, a tool call's command and output",
  },
  commands: {
    latest: "Jump to the latest item and follow the reply",
    "<number>": "Go to that turn",
  },
});

/** How long `reveal` waits for a row to be drawn, in frames. */
export const REVEAL_FRAMES = 12;

/** Resolves on the next frame. */
export function nextFrame(): Promise<void> {
  return new Promise((resolve) => {
    if (typeof requestAnimationFrame === "function") requestAnimationFrame(() => resolve());
    else setTimeout(resolve, 16);
  });
}

/** What `find` gives once it gives something, waiting up to `frames` frames; else null. */
export async function waitFor<T>(find: () => T | null, frames = REVEAL_FRAMES): Promise<T | null> {
  for (let i = 0; i < frames; i++) {
    const found = find();
    if (found !== null) return found;
    await nextFrame();
  }
  return find();
}

/** The drawn row of `pane` with this id, if any. */
export function drawnRow(pane: HTMLElement | null, id: string): HTMLElement | null {
  if (pane === null) return null;
  for (const el of pane.querySelectorAll<HTMLElement>("[data-keys-row]")) {
    if (el.getAttribute("data-keys-row") === id) return el;
  }
  return null;
}

/**
 * Whether the focus is nowhere in particular (the page, or the main area itself), so that a
 * view that opens may put the cursor somewhere: after a route change the frame has moved it
 * to the main area. Anywhere else, the person put it there.
 */
export function focusIsFree(): boolean {
  const active = document.activeElement;
  if (active === null || active === document.body || active === document.documentElement) {
    return true;
  }
  return active instanceof HTMLElement && active.hasAttribute("data-main-area");
}
