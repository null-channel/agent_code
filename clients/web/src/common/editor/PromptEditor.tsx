// The prompt as a Vim editor (docs/keyboard.md 8): CodeMirror 6 with `@replit/codemirror-vim`,
// used by both prompt boxes (a session's and a project's page) while the Vim keys are on.
// With them off those boxes are plain text areas and this is not drawn.
//
// What it adds to Vim, the same in both boxes:
//
// - It is in INSERT whenever it gets the focus (a click, `i` or `gi`, a page opening in it),
//   so a person who never presses Esc never meets its other modes. Focus that only comes
//   back (the command line closing, the window or Vim's own search line handing it back)
//   keeps the mode it had.
// - Esc in its NORMAL mode, with nothing half typed, leaves it as Esc leaves any field; so
//   does `Ctrl-w k`. `:` there opens the app's command line, and the focus comes back.
// - `Ctrl-v` pastes in every mode (images come in that way); blockwise Visual is `Ctrl-q`.
// - The bottom line shows its mode (NORMAL, VISUAL, V-LINE, V-BLOCK, REPLACE).
//
// The box's own keys (send, the history, a completion list) are the caller's: `onKey` hears
// every key before Vim does, with the mode and whether keys of a Vim command are half typed.

import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import {
  type CSSProperties,
  type Ref,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from "react";
import { type KeysApi, promptAttrs, useKeyEngine, useKeyMode, useKeys } from "../hooks/keys";
import "./editor.css";
import { EDITOR_KEYS } from "./keys";
import { baseExtensions, type Configurable, EditorCompartments, external } from "./setup";
import { keepEditorStyles } from "./styles";
import {
  type AppSequence,
  installVimKeys,
  modeLabel,
  onVimModeChange,
  setSequenceHandler,
  type VimMode,
  vimEscape,
  vimInsert,
  vimMode,
  vimPending,
} from "./vim";

/** A key typed in the editor, as `onKey` hears it. */
export interface EditorKey {
  readonly key: string;
  readonly shiftKey: boolean;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
  readonly altKey: boolean;
  /** The editor's Vim mode. */
  readonly mode: VimMode;
  /** Keys of a Vim command are half typed (a count, an operator, `g`): Vim's key, then. */
  readonly pending: boolean;
  /** The caret is on the first line, with nothing selected. */
  readonly caretOnFirstLine: boolean;
  /** The caret is on the last line, with nothing selected. */
  readonly caretOnLastLine: boolean;
  /** The editor holds no text. */
  readonly empty: boolean;
}

export interface PromptEditorHandle {
  /** Puts the caret in the editor, in INSERT. */
  focus(): void;
  /** Moves the caret to `at` (an offset in the text). */
  setCaret(at: number): void;
}

export interface PromptEditorProps {
  readonly value: string;
  /** The text as typed, and where the caret is. */
  readonly onChange: (text: string, caret: number) => void;
  /** The caret moved (or the text changed). */
  readonly onCaret?: (caret: number) => void;
  /** The Vim mode changed. */
  readonly onMode?: (mode: VimMode) => void;
  /** A key, before Vim hears it. Return true when it was taken: Vim then never sees it. */
  readonly onKey?: (key: EditorKey) => boolean;
  /** `ga` in the editor's NORMAL mode. */
  readonly onSequence?: (keys: Exclude<AppSequence, "<C-w>k" | "<C-w><C-k>">) => void;
  /** A paste, before the editor takes its text. Call `preventDefault` to keep it out. */
  readonly onPaste?: (e: ClipboardEvent) => void;
  readonly placeholder?: string;
  readonly disabled?: boolean;
  /** The id of the element that names the editor (its label). */
  readonly labelledBy: string;
  /** More attributes for the element that takes the text (`id`, a combobox's `aria-*`). */
  readonly attributes?: Readonly<Record<string, string>>;
  /** How many lines tall it is when empty; it grows with its text, then scrolls. */
  readonly rows: number;
  /** Classes for the box around the text (its border). */
  readonly className?: string;
  readonly handle?: Ref<PromptEditorHandle>;
}

function configurable(p: PromptEditorProps): Configurable {
  const disabled = p.disabled === true;
  return {
    placeholder: p.placeholder ?? "",
    editable: !disabled,
    attributes: {
      ...(disabled ? { "aria-disabled": "true" } : promptAttrs),
      "aria-labelledby": p.labelledBy,
      // As a text box: spelling checked, sentences capitalised on a phone.
      spellcheck: "true",
      autocorrect: "on",
      autocapitalize: "sentences",
      ...p.attributes,
    },
  };
}

function keyOf(e: KeyboardEvent, view: EditorView): EditorKey {
  const { state } = view;
  const sel = state.selection.main;
  const doc = state.doc;
  return {
    key: e.key,
    shiftKey: e.shiftKey,
    ctrlKey: e.ctrlKey,
    metaKey: e.metaKey,
    altKey: e.altKey,
    mode: vimMode(view),
    pending: vimPending(view),
    caretOnFirstLine: sel.empty && doc.lineAt(sel.head).number === 1,
    caretOnLastLine: sel.empty && doc.lineAt(sel.head).number === doc.lines,
    empty: doc.length === 0,
  };
}

const onlyCtrl = (e: KeyboardEvent) => e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey;
const plain = (e: KeyboardEvent) => !e.ctrlKey && !e.altKey && !e.metaKey;

export function PromptEditor(props: PromptEditorProps) {
  const host = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const latest = useRef(props);
  latest.current = props;
  const keys = useKeyEngine();
  // Its keys are heard by the editor itself; registered so the help lists them here first.
  useKeys(EDITOR_KEYS, {});
  // The engine's actions while the keys are on; kept to clear the bottom line's mode after.
  const engine = useRef<KeysApi>(keys);
  if (keys.enabled) engine.current = keys;
  const compartments = useRef(new EditorCompartments());
  const shown = useRef<Configurable>(configurable(props));
  // The next focus only comes back (from the command line): the mode stays.
  const keepMode = useRef(false);

  useLayoutEffect(() => {
    const parent = host.current;
    if (parent === null) return;
    installVimKeys();
    const report = (view: EditorView) => {
      const mode = vimMode(view);
      latest.current.onMode?.(mode);
      if (view.hasFocus) engine.current.showFieldMode(modeLabel(mode));
    };
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: latest.current.value,
        selection: { anchor: latest.current.value.length },
        extensions: [
          baseExtensions((e) => {
            latest.current.onPaste?.(e);
            return e.defaultPrevented;
          }),
          compartments.current.initial(shown.current),
          EditorView.updateListener.of((u) => {
            const caret = u.state.selection.main.head;
            const own = u.transactions.some((t) => t.annotation(external) === true);
            if (u.docChanged && !own) latest.current.onChange(u.state.doc.toString(), caret);
            if (u.docChanged || u.selectionSet) latest.current.onCaret?.(caret);
          }),
        ],
      }),
    });
    viewRef.current = view;
    keepEditorStyles(view.dom.ownerDocument);
    // A page that opens with the caret in its prompt takes keys at once: INSERT from the start.
    vimInsert(view);
    const offMode = onVimModeChange(view, () => report(view));
    setSequenceHandler(view, (seq) => {
      if (seq === "ga") latest.current.onSequence?.(seq);
      else engine.current.leaveField(view.contentDOM);
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.target !== view.contentDOM || e.isComposing || e.keyCode === 229) return;
      const take = () => {
        e.preventDefault();
        e.stopPropagation();
      };
      if (latest.current.onKey?.(keyOf(e, view)) === true) {
        take();
        return;
      }
      const mode = vimMode(view);
      if (onlyCtrl(e) && e.key.toLowerCase() === "v") {
        // The browser pastes; Vim must not hear it (it would start blockwise Visual).
        e.stopPropagation();
        return;
      }
      if (e.key === "Escape" && mode === "normal") {
        take();
        if (vimPending(view)) vimEscape(view);
        else engine.current.leaveField(view.contentDOM);
        return;
      }
      const visual = mode.startsWith("visual");
      if (e.key === ":" && plain(e) && (mode === "normal" || visual) && !vimPending(view)) {
        take();
        if (visual) vimEscape(view);
        keepMode.current = true;
        engine.current.openCommand();
      }
    };
    // In the capture phase on the editor's root: before Vim and CodeMirror hear the key.
    view.dom.addEventListener("keydown", onKeyDown, true);

    // Leaving the window keeps the focus where it was: coming back keeps the mode.
    let windowLeft = false;
    // The focus is in the editor's own search line (`/`, `?`), which is inside the editor
    // but not its text: coming back from it keeps the mode. Vim takes the line away before
    // it gives the focus back, so the focus event cannot say where it came from.
    let inOwnLine = false;
    const onFocus = (e: FocusEvent) => {
      const from = e.relatedTarget;
      const inside = inOwnLine || (from instanceof Node && view.dom.contains(from));
      if (!keepMode.current && !windowLeft && !inside) vimInsert(view);
      keepMode.current = false;
      windowLeft = false;
      inOwnLine = false;
      report(view);
    };
    const onBlur = (e: FocusEvent) => {
      const to = e.relatedTarget;
      inOwnLine = to instanceof Node && view.dom.contains(to);
      windowLeft = document.activeElement === view.contentDOM;
      engine.current.showFieldMode(null);
    };
    // The focus left the search line for somewhere else (a click away): the next focus in
    // the text is an ordinary one. Vim's own way back comes at once, before this runs.
    const onLineLeft = (e: FocusEvent) => {
      if (e.target === view.contentDOM || !inOwnLine) return;
      const to = e.relatedTarget;
      if (to instanceof Node && view.dom.contains(to)) return;
      window.setTimeout(() => {
        if (document.activeElement !== view.contentDOM) inOwnLine = false;
      }, 0);
    };
    view.contentDOM.addEventListener("focus", onFocus);
    view.contentDOM.addEventListener("blur", onBlur);
    view.dom.addEventListener("focusout", onLineLeft);
    return () => {
      view.dom.removeEventListener("keydown", onKeyDown, true);
      view.dom.removeEventListener("focusout", onLineLeft);
      view.contentDOM.removeEventListener("focus", onFocus);
      view.contentDOM.removeEventListener("blur", onBlur);
      setSequenceHandler(view, null);
      offMode();
      if (view.hasFocus) engine.current.showFieldMode(null);
      view.destroy();
      viewRef.current = null;
    };
  }, []);

  // The command line closed without giving the focus back (its command went elsewhere): the
  // next focus is an ordinary one.
  const mode = useKeyMode();
  useEffect(() => {
    if (mode !== "COMMAND") keepMode.current = false;
  }, [mode]);

  // Follow `value` when it changes from outside (a prompt from the history, a sent prompt).
  useLayoutEffect(() => {
    const view = viewRef.current;
    if (view === null) return;
    const doc = view.state.doc.toString();
    if (doc === props.value) return;
    view.dispatch({
      changes: { from: 0, to: doc.length, insert: props.value },
      selection: { anchor: props.value.length },
      annotations: external.of(true),
    });
  }, [props.value]);

  const next = configurable(props);
  useLayoutEffect(() => {
    const view = viewRef.current;
    if (view === null) return;
    compartments.current.update(view, shown.current, next);
    shown.current = next;
  });

  useImperativeHandle(
    props.handle,
    () => ({
      focus: () => viewRef.current?.focus(),
      setCaret: (at) => {
        const view = viewRef.current;
        if (view === null) return;
        const anchor = Math.max(0, Math.min(at, view.state.doc.length));
        view.dispatch({ selection: { anchor }, scrollIntoView: true });
      },
    }),
    [],
  );

  // A custom property, set through the style object (allowed by `style-src 'self'`).
  const rows = { "--ac-editor-rows": String(props.rows) } as CSSProperties;
  return (
    <div
      ref={host}
      className={`ac-editor ${props.className ?? ""}`}
      style={rows}
      data-testid="prompt-editor"
    />
  );
}
