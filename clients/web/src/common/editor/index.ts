// The prompt as a Vim editor (docs/keyboard.md 8), shared by the session's prompt box and
// the project page's. Used only while the Vim keys are on; with them off both boxes are
// plain text areas.

export { EDITOR_KEYS } from "./keys";
export {
  type EditorKey,
  PromptEditor,
  type PromptEditorHandle,
  type PromptEditorProps,
} from "./PromptEditor";
export type { VimMode } from "./vim";
