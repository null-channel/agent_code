// The session's prompt box: with the Vim keys on, the prompt editor (common/editor); with
// them off, the plain text area of round 0, exactly as it was. Both are a combobox over the
// completion list and hear the same keys (prompt-keys.ts); what each key does is the
// composer's (`onAction`).

import {
  type ClipboardEvent as ReactClipboardEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type Ref,
  useEffect,
  useImperativeHandle,
  useRef,
} from "react";
import {
  type EditorKey,
  PromptEditor,
  type PromptEditorHandle,
  type VimMode,
} from "../../common/editor";
import { promptAttrs } from "../../common/hooks/keys";
import { type KeyAction, type KeyInput, keyAction, type PromptState } from "./prompt-keys";

/** The tallest the text area grows before it scrolls, in pixels (the editor's is in CSS). */
const MAX_HEIGHT = 320;

export interface PromptBoxHandle {
  focus(): void;
  setCaret(at: number): void;
}

export interface PromptBoxProps {
  /** The Vim keys are on: the editor. */
  readonly vim: boolean;
  readonly id: string;
  readonly text: string;
  readonly placeholder: string;
  readonly dragging: boolean;
  /** The completion list's element id while it is open, and its active option's. */
  readonly list: { readonly id: string; readonly active: string | undefined } | null;
  /** The list is open with options to choose from (its keys apply). */
  readonly completing: boolean;
  readonly browsingHistory: boolean;
  readonly onText: (text: string, caret: number) => void;
  readonly onCaret: (caret: number) => void;
  readonly onMode: (mode: VimMode) => void;
  readonly onAction: (action: KeyAction) => void;
  /** `ga` in the editor's NORMAL mode. */
  readonly onRemoveAttachments: () => void;
  readonly onPaste: (e: ClipboardEvent) => void;
  readonly handle: Ref<PromptBoxHandle>;
}

/** Runs the key's action; true when the key was the prompt's. */
function run(p: PromptBoxProps, input: KeyInput, state: PromptState): boolean {
  const action = keyAction(input, state);
  if (action !== "none") {
    p.onAction(action);
    return true;
  }
  // Handled: only the list closes (also one showing only a note), not a dialog or drawer
  // around it (focus-trap.ts).
  if (input.key === "Escape" && p.list !== null && (state.mode ?? "insert") === "insert") {
    p.onAction("complete-close");
    return true;
  }
  return false;
}

export function PromptBox(p: PromptBoxProps) {
  const area = useRef<HTMLTextAreaElement>(null);
  const editor = useRef<PromptEditorHandle>(null);
  useImperativeHandle(
    p.handle,
    () => ({
      focus: () => (area.current ?? editor.current)?.focus(),
      setCaret: (at) => {
        if (area.current !== null) area.current.setSelectionRange(at, at);
        else editor.current?.setCaret(at);
      },
    }),
    [],
  );

  // The text area grows with its text.
  // biome-ignore lint/correctness/useExhaustiveDependencies: measures when the text changes.
  useEffect(() => {
    const el = area.current;
    if (el === null) return;
    // Measure its natural height even when the resized panel stretches the field.
    el.style.flex = "none";
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
    el.style.removeProperty("flex");
  }, [p.text, p.vim]);

  const combobox = {
    role: "combobox",
    "aria-expanded": String(p.completing),
    "aria-autocomplete": "list",
    ...(p.list !== null ? { "aria-controls": p.list.id } : {}),
    ...(p.completing && p.list?.active !== undefined
      ? { "aria-activedescendant": p.list.active }
      : {}),
  };
  const outline = p.dragging ? " outline-2 outline-dashed outline-accent" : "";

  if (p.vim) {
    const labelId = `${p.id}-label`;
    const onKey = (k: EditorKey) =>
      run(
        p,
        { ...k, composing: false },
        {
          completing: p.completing,
          caretOnFirstLine: k.caretOnFirstLine,
          caretOnLastLine: k.caretOnLastLine,
          browsingHistory: p.browsingHistory,
          empty: k.empty,
          vim: true,
          mode: k.mode,
          pending: k.pending,
        },
      );
    return (
      <>
        <span id={labelId} className="sr-only">
          Prompt
        </span>
        <PromptEditor
          handle={editor}
          value={p.text}
          rows={2}
          labelledBy={labelId}
          placeholder={p.placeholder}
          attributes={{ id: p.id, ...combobox }}
          className={`block w-full rounded-md border border-line bg-surface focus-within:outline-2 focus-within:outline-accent${outline}`}
          onChange={p.onText}
          onCaret={p.onCaret}
          onMode={p.onMode}
          onKey={onKey}
          onSequence={p.onRemoveAttachments}
          onPaste={p.onPaste}
        />
      </>
    );
  }

  const onKeyDown = (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    const el = e.currentTarget;
    const noSelection = el.selectionStart === el.selectionEnd;
    const taken = run(
      p,
      {
        key: e.key,
        shiftKey: e.shiftKey,
        ctrlKey: e.ctrlKey,
        metaKey: e.metaKey,
        altKey: e.altKey,
        composing: e.nativeEvent.isComposing,
      },
      {
        completing: p.completing,
        caretOnFirstLine: noSelection && !el.value.slice(0, el.selectionStart).includes("\n"),
        caretOnLastLine: noSelection && !el.value.slice(el.selectionEnd).includes("\n"),
        browsingHistory: p.browsingHistory,
        empty: el.value === "",
      },
    );
    if (taken) e.preventDefault();
  };

  return (
    <>
      <label htmlFor={p.id} className="sr-only">
        Prompt
      </label>
      <textarea
        id={p.id}
        ref={area}
        {...promptAttrs}
        rows={2}
        className={`block w-full resize-none rounded-md border border-line bg-surface px-2.5 py-2 text-sm text-fg placeholder:text-muted focus:outline-2 focus:outline-accent${outline}`}
        placeholder={p.placeholder}
        value={p.text}
        role="combobox"
        aria-expanded={p.completing}
        aria-controls={p.list?.id}
        aria-autocomplete="list"
        aria-activedescendant={p.completing ? p.list?.active : undefined}
        onChange={(e) => p.onText(e.target.value, e.target.selectionStart)}
        onSelect={(e) => p.onCaret(e.currentTarget.selectionStart)}
        onKeyDown={onKeyDown}
        onPaste={(e: ReactClipboardEvent<HTMLTextAreaElement>) => p.onPaste(e.nativeEvent)}
      />
    </>
  );
}
