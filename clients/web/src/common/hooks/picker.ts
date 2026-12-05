// The keys of a picker: a text field over a list (docs/keyboard.md 3.9). The field has the
// caret, so these are the field's own keys, not the key engine's (a text field is INSERT):
// the down and up arrows move, and with the Vim keys on `Ctrl-j` `Ctrl-k` and `Ctrl-n`
// `Ctrl-p` move too (a browser keeps `Ctrl-n` and `Ctrl-p` for itself, so `Ctrl-j` and
// `Ctrl-k` are the ones that always work there).

import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { defineKeys } from "./keys";

/** Listed for the help; the pickers and menus handle these keys themselves. */
export const PICKER_KEYS = defineKeys({
  section: "Pickers and menus",
  keys: {
    "<C-j>": "The next entry",
    "<C-k>": "The previous entry",
    "<C-n>": { help: "The next entry", browser: true },
    "<C-p>": "The previous entry",
  },
});

/** Which way a key moves through a picker's list, or null for any other key. */
export function pickerStep(e: KeyboardEvent | ReactKeyboardEvent, vimKeys: boolean): 1 | -1 | null {
  if (e.altKey || e.metaKey) return null;
  if (!e.ctrlKey) {
    if (e.key === "ArrowDown") return 1;
    if (e.key === "ArrowUp") return -1;
    return null;
  }
  if (!vimKeys || !e.ctrlKey || e.shiftKey) return null;
  const key = e.key.toLowerCase();
  if (key === "j" || key === "n") return 1;
  if (key === "k" || key === "p") return -1;
  return null;
}

/**
 * The entry after `active` (or before it, for -1) in a list of `count`, round from the last
 * to the first. With nothing highlighted (-1), down goes to the first and up to the last.
 */
export function stepIndex(active: number, count: number, dir: 1 | -1): number {
  if (count === 0) return -1;
  if (active < 0) return dir > 0 ? 0 : count - 1;
  return (active + dir + count) % count;
}
