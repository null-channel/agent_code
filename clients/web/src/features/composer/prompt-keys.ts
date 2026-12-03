// What a key press in the prompt does: send, move in the completion list, step through the
// history, or nothing special. Kept apart from the component so the rules are easy to read
// and test.

import type { EnterMode } from "./prefs";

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
  readonly enterMode: EnterMode;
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
  const plain = !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey;
  if (s.completing) {
    if (e.key === "ArrowDown" && plain) return "complete-next";
    if (e.key === "ArrowUp" && plain) return "complete-prev";
    if ((e.key === "Enter" || e.key === "Tab") && plain) return "complete-pick";
    if (e.key === "Escape") return "complete-close";
  }
  if (e.key === "Enter") {
    if (e.ctrlKey || e.metaKey) return "send";
    if (e.altKey) return "none";
    if (s.enterMode === "send") return e.shiftKey ? "none" : "send";
    return e.shiftKey ? "send" : "none";
  }
  if (plain && e.key === "ArrowUp" && s.caretOnFirstLine && (s.empty || s.browsingHistory)) {
    return "history-prev";
  }
  if (plain && e.key === "ArrowDown" && s.caretOnLastLine && s.browsingHistory) {
    return "history-next";
  }
  return "none";
}
