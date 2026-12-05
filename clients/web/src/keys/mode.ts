// The mode, as Vim shows it at the bottom left. COMMAND and HINT are the engine's own states;
// NORMAL and INSERT follow the caret: in a text field, in editable content, or while an
// input method composes, keys type (INSERT); anywhere else they are commands (NORMAL).

import { type ReadableStore, ValueStore } from "@agentcode/client";
import { takesText } from "./dom";

export type Mode = "NORMAL" | "INSERT" | "COMMAND" | "HINT";

/** What the mode is derived from. */
export interface ModeInputs {
  /** The focused element. */
  readonly active: Element | null;
  /** An input method is composing. */
  readonly composing: boolean;
  /** The command line is open. */
  readonly command: boolean;
  /** Hint mode is on. */
  readonly hint: boolean;
}

export function deriveMode(inputs: ModeInputs): Mode {
  if (inputs.hint) return "HINT";
  if (inputs.command) return "COMMAND";
  if (inputs.composing || takesText(inputs.active)) return "INSERT";
  return "NORMAL";
}

/**
 * The mode store: follows the focus and input methods once `attach`ed, and the engine tells
 * it when the command line or hint mode opens and closes.
 */
export class ModeStore implements ReadableStore<Mode> {
  private readonly value = new ValueStore<Mode>("NORMAL");
  private composing = false;
  private command = false;
  private hint = false;

  readonly getSnapshot = (): Mode => this.value.getSnapshot();
  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  /** Follows focus and composition in `win` until the returned function is called. */
  attach(win: Window): () => void {
    const update = () => this.update();
    const onStart = () => {
      this.composing = true;
      this.update();
    };
    const onEnd = () => {
      this.composing = false;
      this.update();
    };
    // A focus change ends any composition the old field had.
    const onFocus = () => {
      this.composing = false;
      // After the browser has moved the focus.
      queueMicrotask(update);
    };
    win.addEventListener("focusin", onFocus, true);
    win.addEventListener("focusout", onFocus, true);
    win.addEventListener("compositionstart", onStart, true);
    win.addEventListener("compositionend", onEnd, true);
    this.update();
    return () => {
      win.removeEventListener("focusin", onFocus, true);
      win.removeEventListener("focusout", onFocus, true);
      win.removeEventListener("compositionstart", onStart, true);
      win.removeEventListener("compositionend", onEnd, true);
    };
  }

  setCommand(open: boolean): void {
    this.command = open;
    this.update();
  }

  setHint(on: boolean): void {
    this.hint = on;
    this.update();
  }

  /** Whether an input method is composing now. */
  isComposing(): boolean {
    return this.composing;
  }

  update(): void {
    this.value.set(
      deriveMode({
        active: typeof document === "undefined" ? null : document.activeElement,
        composing: this.composing,
        command: this.command,
        hint: this.hint,
      }),
    );
  }
}
