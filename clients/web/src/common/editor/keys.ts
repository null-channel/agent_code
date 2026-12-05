// The prompt editor's keys, for the help (`?`) and Settings > Keyboard only: a summary of
// what Vim offers in the prompt and the app's own keys there, not a Vim reference. Nothing
// here is bound by the engine; the editor hears these keys itself.

import { defineKeys } from "../hooks/keys";

export const EDITOR_KEYS = defineKeys({
  section: "Prompt editor",
  keys: {
    "<Esc>": "In the prompt: its NORMAL mode; Esc there leaves the prompt",
    i: "In the prompt's NORMAL: INSERT, as in Vim (a, o, A, I, O too)",
    w: "In the prompt's NORMAL: Vim's motions (w b e 0 $ f t gg G %), with counts",
    d: "Vim's operators (d c y > <, gu gU) on motions and text objects (iw, a\", ip)",
    v: "Visual mode on the prompt's text (V by lines)",
    "<C-q>": { help: "Blockwise Visual mode in the prompt", browser: true },
    u: "In the prompt's NORMAL: undo; Ctrl-r redoes, . repeats the last change",
    p: 'Put from Vim\'s registers ("a to "z); "+y and "+p use the system clipboard',
    "/": "In the prompt's NORMAL: search its text (? backwards; n, N the next)",
    ":": "In the prompt's NORMAL: the command line, then back to the prompt",
    "<CR>": "In the prompt's NORMAL: send (in INSERT too; Shift+Enter adds a line)",
    "<C-s>": "In the prompt: send, from any mode",
    "<C-v>": "In the prompt: paste, in every mode (images too)",
    "<C-w>k": { help: "In the prompt's NORMAL: leave the prompt", browser: true },
  },
});
