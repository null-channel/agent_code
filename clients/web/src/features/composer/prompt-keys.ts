// What a key press in the prompt does: send, move in the completion list, step through the
// history, stop the turn, or nothing special (the text box's or Vim's own key). Kept apart
// from the component so the rules are easy to read and test.

import type { VimMode } from "../../common/editor";

export interface KeyInput {
  readonly key: string;
  readonly shiftKey: boolean;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
  readonly altKey: boolean;
  /** True while an input method is composing (Enter then confirms the composition). */
  readonly composing: boolean;
}

export interface PromptState {
  /** The completion list is open with at least one option. */
  readonly completing: boolean;
  /** The caret is on the first line (no selection). */
  readonly caretOnFirstLine: boolean;
  /** The caret is on the last line (no selection). */
  readonly caretOnLastLine: boolean;
  /** The person is stepping through the history. */
  readonly browsingHistory: boolean;
  /** The prompt holds no text. */
  readonly empty: boolean;
  /**
   * The Vim keys are on (docs/keyboard.md 3.5): Ctrl-s sends, Ctrl-p and Ctrl-n (or Ctrl-k
   * and Ctrl-j, which a browser gives up) step through the history, or through the
   * completion list while it is open.
   */
  readonly vim?: boolean;
  /** The prompt editor's Vim mode (docs/keyboard.md 8); absent for the plain text box. */
  readonly mode?: VimMode;
  /** Keys of a Vim command are half typed in the editor: they are Vim's. */
  readonly pending?: boolean;
}

/** Ctrl and nothing else but the key. */
function ctrlOnly(e: KeyInput): boolean {
  return e.ctrlKey && !e.shiftKey && !e.metaKey && !e.altKey;
}

/** The prompt's own keys while the Vim keys are on, or null for the usual ones. */
function vimAction(e: KeyInput, s: PromptState): KeyAction | null {
  if (!ctrlOnly(e)) return null;
  const key = e.key.toLowerCase();
  if (key === "s") return "send";
  const back = key === "p" || key === "k";
  const forward = key === "n" || key === "j";
  if (!back && !forward) return null;
  if (s.completing) return back ? "complete-prev" : "complete-next";
  return back ? "history-prev" : "history-next";
}

export type KeyAction =
  | "send"
  | "latest"
  | "complete-next"
  | "complete-prev"
  | "complete-pick"
  | "complete-close"
  | "history-prev"
  | "history-next"
  | "stop"
  | "none";

/** The arrow keys at the first or last line step through the history, as in the text box. */
function historyArrow(e: KeyInput, s: PromptState, plain: boolean): KeyAction | null {
  if (plain && e.key === "ArrowUp" && s.caretOnFirstLine && (s.empty || s.browsingHistory)) {
    return "history-prev";
  }
  if (plain && e.key === "ArrowDown" && s.caretOnLastLine && s.browsingHistory) {
    return "history-next";
  }
  return null;
}

/** In the editor's NORMAL mode: Enter sends as in the plugin, Ctrl-c stops the turn. */
function normalAction(e: KeyInput, s: PromptState, plain: boolean): KeyAction {
  if (e.key === "Escape") return "latest";
  if (e.key === "Enter" && (plain || e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey) {
    return "send";
  }
  if (ctrlOnly(e) && e.key.toLowerCase() === "c") return "stop";
  return historyArrow(e, s, plain) ?? "none";
}

export function keyAction(e: KeyInput, s: PromptState): KeyAction {
  if (e.composing) return "none";
  const mode = s.mode ?? "insert";
  // Visual mode and half-typed Vim keys are Vim's, all but Ctrl-s.
  const vims = mode.startsWith("visual") || (mode === "normal" && s.pending === true);
  const vim = s.vim === true ? vimAction(e, s) : null;
  if (vim === "send" || (vim !== null && !vims)) return vim;
  if (vims) return "none";
  const plain = !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey;
  if (mode === "normal") return normalAction(e, s, plain);
  if (s.completing) {
    if (e.key === "ArrowDown" && plain) return "complete-next";
    if (e.key === "ArrowUp" && plain) return "complete-prev";
    if ((e.key === "Enter" || e.key === "Tab") && plain) return "complete-pick";
    if (e.key === "Escape") return "complete-close";
  }
  if (e.key === "Enter") {
    // Enter sends and Shift+Enter makes a new line. That is not a setting. Ctrl or Cmd
    // with Enter sends as well, for hands that learned it elsewhere.
    if (e.ctrlKey || e.metaKey) return "send";
    return e.shiftKey || e.altKey ? "none" : "send";
  }
  return historyArrow(e, s, plain) ?? "none";
}
