// What a key press in the prompt does: send, move in the completion list, step through the
// history, or nothing special. Kept apart from the component so the rules are easy to read
// and test.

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
  | "complete-next"
  | "complete-prev"
  | "complete-pick"
  | "complete-close"
  | "history-prev"
  | "history-next"
  | "none";

export function keyAction(e: KeyInput, s: PromptState): KeyAction {
  if (e.composing) return "none";
  const vim = s.vim === true ? vimAction(e, s) : null;
  if (vim !== null) return vim;
  const plain = !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey;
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
  if (plain && e.key === "ArrowUp" && s.caretOnFirstLine && (s.empty || s.browsingHistory)) {
    return "history-prev";
  }
  if (plain && e.key === "ArrowDown" && s.caretOnLastLine && s.browsingHistory) {
    return "history-next";
  }
  return "none";
}
