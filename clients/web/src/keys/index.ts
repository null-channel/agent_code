// The key engine (docs/keyboard.md). Views and features reach it through
// `common/hooks/keys.ts`; the app wires it up from here.

export { BottomLine } from "./BottomLine";
export { ANYWHERE_KEYS, DIALOG_KEYS, MOVING_KEYS } from "./builtin";
export {
  type CommandDoc,
  catalogMaps,
  defineKeys,
  type KeyDoc,
  type KeyMap,
  NUMBER_COMMAND,
} from "./catalog";
export type { RowModel } from "./cursor";
export { KEY_ATTRS } from "./dom";
export { KeyEngine, type KeyUi } from "./engine";
export { KeysRoot } from "./KeysRoot";
export type { Mode } from "./mode";
export { parseKeys, showKeys } from "./notation";
export type {
  CommandContext,
  CommandHandler,
  CommandRun,
  KeyContext,
  KeyHandler,
  KeyHandlers,
  KeyRun,
  Say,
} from "./registry";
export { KEYBOARD_SETTINGS } from "./SettingsPage";
export { KEYS_ENABLED_KEY, type KeySettings, WHICH_KEY_KEY } from "./settings";
