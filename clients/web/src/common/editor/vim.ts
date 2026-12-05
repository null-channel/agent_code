// What the prompt editor asks of `@replit/codemirror-vim`: the mode it is in, whether keys of
// a command are half typed, entering INSERT, and the few Vim keys the app adds in the
// prompt's NORMAL mode (`ga` and `Ctrl-w k`; docs/keyboard.md 3.5 and 8).
//
// Vim's key map is one for the whole page (the library keeps it in module state), so the
// app's keys are mapped once, to one action, and the action asks the editor it was typed in
// what to do (`setSequenceHandler`).

import type { EditorView } from "@codemirror/view";
import { type CodeMirror, getCM, Vim } from "@replit/codemirror-vim";

/** The Vim mode of an editor. REPLACE is INSERT that types over the text (`R`). */
export type VimMode = "insert" | "replace" | "normal" | "visual" | "visual-line" | "visual-block";

/** Keys of the prompt's NORMAL mode that the app maps; the editor says what they do. */
export const APP_SEQUENCES = ["ga", "<C-w>k", "<C-w><C-k>"] as const;
export type AppSequence = (typeof APP_SEQUENCES)[number];

const ACTION = "agentcodeSequence";
const handlers = new WeakMap<EditorView, (keys: AppSequence) => void>();
let installed = false;

/** Maps the app's keys into Vim's key map, once per page. */
export function installVimKeys(): void {
  if (installed) return;
  installed = true;
  // Vim ignores Ctrl-w in NORMAL (there are no windows); it is the start of `Ctrl-w k` here.
  Vim.unmap("<C-w>", "normal");
  Vim.defineAction(ACTION, (cm, args) => {
    const keys = (args as { keys?: AppSequence }).keys;
    if (keys !== undefined) handlers.get(cm.cm6)?.(keys);
  });
  for (const keys of APP_SEQUENCES) {
    Vim.mapCommand(keys, "action", ACTION, { keys }, { context: "normal" });
  }
}

/** Says what the app's keys do in `view` (null: nothing). */
export function setSequenceHandler(
  view: EditorView,
  handler: ((keys: AppSequence) => void) | null,
): void {
  if (handler === null) handlers.delete(view);
  else handlers.set(view, handler);
}

function cmOf(view: EditorView): CodeMirror | null {
  return getCM(view);
}

/** The Vim mode `view` is in (INSERT while Vim is not running in it). */
export function vimMode(view: EditorView): VimMode {
  const cm = cmOf(view);
  const vim = cm?.state.vim;
  if (cm === null || vim === undefined || vim === null) return "insert";
  if (vim.insertMode) return cm.state.overwrite === true ? "replace" : "insert";
  if (vim.visualMode) {
    if (vim.visualLine) return "visual-line";
    return vim.visualBlock ? "visual-block" : "visual";
  }
  return "normal";
}

/** What the bottom line shows for a mode: null for INSERT, which the engine shows itself. */
export function modeLabel(mode: VimMode): string | null {
  switch (mode) {
    case "insert":
      return null;
    case "replace":
      return "REPLACE";
    case "normal":
      return "NORMAL";
    case "visual":
      return "VISUAL";
    case "visual-line":
      return "V-LINE";
    case "visual-block":
      return "V-BLOCK";
  }
}

/**
 * Whether keys of a Vim command are half typed in `view`: a count, an operator, a register,
 * the start of a longer key (`g`, `Ctrl-w`), or a character still to come (`f`, `r`).
 */
export function vimPending(view: EditorView): boolean {
  const vim = cmOf(view)?.state.vim;
  if (vim === undefined || vim === null) return false;
  const input = vim.inputState;
  return (
    input.keyBuffer.length > 0 ||
    input.operator !== null ||
    input.prefixRepeat.length > 0 ||
    input.motionRepeat.length > 0 ||
    input.registerName !== undefined ||
    vim.expectLiteralNext === true
  );
}

/**
 * Esc as Vim takes it: drops half-typed keys (in NORMAL, `<Esc>` matches no command, which
 * clears them), and leaves INSERT or VISUAL for NORMAL.
 */
export function vimEscape(view: EditorView): void {
  const cm = cmOf(view);
  if (cm !== null) Vim.handleKey(cm, "<Esc>", "user");
}

/** Puts `view` in INSERT, from any mode, with the caret where it is. */
export function vimInsert(view: EditorView): void {
  const cm = cmOf(view);
  if (cm === null) return;
  const mode = vimMode(view);
  if (mode === "insert") return;
  // Out of VISUAL, REPLACE or a half-typed command first: then `i` is Vim's `i`.
  if (mode !== "normal" || vimPending(view)) vimEscape(view);
  Vim.handleKey(cm, "i", "user");
}

/** Calls `listener` whenever the Vim mode of `view` changes; returns the removal. */
export function onVimModeChange(view: EditorView, listener: () => void): () => void {
  const cm = cmOf(view);
  if (cm === null) return () => {};
  cm.on("vim-mode-change", listener);
  return () => cm.off("vim-mode-change", listener);
}
