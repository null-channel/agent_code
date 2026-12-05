// The prompt boxes as the walks find them. With the Vim keys on (the default) a prompt box
// is the prompt editor (CodeMirror: an editable element holding a line element per line);
// with them off it is a text area. Both carry `data-keys-prompt` while they can be typed in.

/** XPath of a prompt box (append to a container's XPath). */
export const PROMPT = "//*[@data-keys-prompt]";

/** XPath of the session's prompt box (a combobox over its completion list). */
export const SESSION_PROMPT = "//*[@data-keys-prompt][@role='combobox']";

/**
 * A JavaScript function expression giving the text in a prompt box (the editor's lines,
 * without its placeholder; a text area's value): `(${PROMPT_TEXT})(element)`.
 */
export const PROMPT_TEXT = `(el) => {
  if (el === null || el === undefined) return null;
  if (el.tagName === "TEXTAREA") return el.value;
  return [...el.querySelectorAll(".cm-line")]
    .map((line) => {
      const copy = line.cloneNode(true);
      for (const extra of copy.querySelectorAll(".cm-placeholder, .cm-widgetBuffer")) extra.remove();
      return copy.textContent;
    })
    .join("\\n");
}`;

/** A JavaScript expression: the session's prompt box as drawn (the editor's whole box). */
export const PROMPT_BOX = `(document.querySelector("[data-testid=prompt-editor]") ?? document.querySelector("textarea"))`;

/** A JavaScript expression: whether the focus is in a prompt box. */
export const FOCUS_IN_PROMPT = `document.activeElement?.hasAttribute("data-keys-prompt") === true`;
