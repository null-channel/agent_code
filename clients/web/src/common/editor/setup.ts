// The CodeMirror extensions of the prompt editor: Vim, undo, the ordinary editing keys of a
// text box, wrapping, and what is configured from the component's props (the placeholder,
// whether it can be edited, the content element's attributes), each in a compartment so a
// new prop reconfigures it in place, keeping the text, the mode and the undo history.

import { history, historyKeymap, insertNewline, standardKeymap } from "@codemirror/commands";
import { Annotation, Compartment, EditorState, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, keymap, placeholder } from "@codemirror/view";
import { vim } from "@replit/codemirror-vim";

/** Marks a change the component makes to follow its `value`: not a change to report back. */
export const external = Annotation.define<boolean>();

export interface Configurable {
  readonly placeholder: string;
  readonly editable: boolean;
  readonly attributes: Readonly<Record<string, string>>;
}

export class EditorCompartments {
  private readonly placeholder = new Compartment();
  private readonly editable = new Compartment();
  private readonly attributes = new Compartment();

  /** The extensions for `c`, to create the editor with. */
  initial(c: Configurable): Extension[] {
    return [
      this.placeholder.of(placeholderOf(c.placeholder)),
      this.editable.of(editableOf(c.editable)),
      this.attributes.of(EditorView.contentAttributes.of({ ...c.attributes })),
    ];
  }

  /** Reconfigures what changed between `before` and `after`. */
  update(view: EditorView, before: Configurable, after: Configurable): void {
    const effects = [];
    if (before.placeholder !== after.placeholder) {
      effects.push(this.placeholder.reconfigure(placeholderOf(after.placeholder)));
    }
    if (before.editable !== after.editable) {
      effects.push(this.editable.reconfigure(editableOf(after.editable)));
    }
    if (!sameAttributes(before.attributes, after.attributes)) {
      effects.push(
        this.attributes.reconfigure(EditorView.contentAttributes.of({ ...after.attributes })),
      );
    }
    if (effects.length > 0) view.dispatch({ effects });
  }
}

function placeholderOf(text: string): Extension {
  return text === "" ? [] : placeholder(text);
}

function editableOf(on: boolean): Extension {
  return [EditorView.editable.of(on), EditorState.readOnly.of(!on)];
}

function sameAttributes(
  a: Readonly<Record<string, string>>,
  b: Readonly<Record<string, string>>,
): boolean {
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((k) => a[k] === b[k]);
}

/**
 * What a text box does with these keys, in INSERT (Vim takes them first in its other
 * modes): Enter and Shift+Enter add a line without indenting (the prompt's own Enter, which
 * sends, is heard before this), the arrows, Home and End, deleting, select all, and undo.
 */
const TEXT_BOX_KEYS = [
  { key: "Enter", run: insertNewline, shift: insertNewline },
  ...standardKeymap.filter((b) => b.key !== "Enter"),
  ...historyKeymap,
];

/** Files dropped on the editor are the page's (images go to the attachments), not text. */
const leaveFiles = EditorView.domEventHandlers({
  drop: (e) => (e.dataTransfer?.files.length ?? 0) > 0,
  dragover: (e) => e.dataTransfer?.types.includes("Files") === true,
});

/** The extensions every prompt editor has, Vim first so its keys come before the others. */
export function baseExtensions(onPaste: (e: ClipboardEvent) => boolean): Extension[] {
  return [
    vim(),
    history(),
    drawSelection(),
    EditorView.lineWrapping,
    keymap.of(TEXT_BOX_KEYS),
    leaveFiles,
    EditorView.domEventHandlers({ paste: (e) => onPaste(e) }),
  ];
}
