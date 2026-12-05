// For tests: the text of a prompt box and its caret, whether the box is the plain text area
// (Vim keys off) or the editor (on). Not used by the app.

import { EditorView } from "@codemirror/view";

function viewOf(el: Element): EditorView | null {
  return el instanceof HTMLElement ? EditorView.findFromDOM(el) : null;
}

/** The text in a prompt box: a text area, or the editor's content element. */
export function boxText(el: Element): string {
  if (el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement) return el.value;
  const view = viewOf(el);
  if (view === null) throw new Error("not a prompt box");
  return view.state.doc.toString();
}

/** What a prompt box shows while it is empty. */
export function boxPlaceholder(el: Element): string | null {
  if (el instanceof HTMLTextAreaElement) return el.placeholder;
  return el.getAttribute("aria-placeholder");
}

/** Whether a prompt box is disabled: it cannot be typed into. */
export function boxDisabled(el: Element): boolean {
  if (el instanceof HTMLTextAreaElement) return el.disabled;
  return (
    el.getAttribute("aria-disabled") === "true" && el.getAttribute("contenteditable") !== "true"
  );
}

/** Puts the caret of a prompt box at `at`. */
export function setBoxCaret(el: Element, at: number): void {
  if (el instanceof HTMLTextAreaElement) {
    el.setSelectionRange(at, at);
    return;
  }
  const view = viewOf(el);
  if (view === null) throw new Error("not a prompt box");
  view.dispatch({ selection: { anchor: at } });
}

/** The CodeMirror view `el` (the editor's content element) belongs to, or null. */
export function editorView(el: Element): EditorView | null {
  return viewOf(el);
}
