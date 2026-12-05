// How views and features reach the key engine (docs/keyboard.md; the web README's
// "Keyboard" section documents each piece with an example). Outside `App` (a component
// rendered alone in a test) every hook here does nothing and reports the keys as off.
//
//   defineKeys(...)            a map of keys and `:` commands with their help; module level
//   useKeys(map, handlers, o)  binds a map's keys and commands while the component is mounted
//   useRowModel(pane, model)   a virtualised pane supplies its own rows
//   useKeyEngine()             say, hint, openHelp, openCommand, run, enterPane, focusRow, leaveField, showFieldMode, enabled
//   useKeysEnabled()           whether the Vim keys are on
//   useKeyMode()               NORMAL, INSERT, COMMAND or HINT (null while the keys are off)
//   useBottomLineSlot()        the bottom line's slot element to portal into, or null
//   paneAttrs, rowAttrs, promptAttrs, KEY_ATTRS   the data attributes the engine reads

import {
  type RefObject,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useSyncExternalStore,
} from "react";
import { AppContext } from "../../app/context";
import type { KeyMap } from "../../keys/catalog";
import type { RowModel } from "../../keys/cursor";
import { KEY_ATTRS } from "../../keys/dom";
import type { KeyEngine } from "../../keys/engine";
import type { Mode } from "../../keys/mode";
import type { KeyHandlers } from "../../keys/registry";

export {
  type CommandDoc,
  defineKeys,
  type KeyDoc,
  type KeyMap,
  NUMBER_COMMAND,
} from "../../keys/catalog";
export type { RowModel } from "../../keys/cursor";
export { KEY_ATTRS } from "../../keys/dom";
export type { Mode } from "../../keys/mode";
export type {
  CommandContext,
  CommandHandler,
  CommandRun,
  KeyContext,
  KeyHandler,
  KeyHandlers,
  KeyRun,
  Say,
} from "../../keys/registry";

function useEngine(): KeyEngine | null {
  return useContext(AppContext)?.keys ?? null;
}

const OFF = { getSnapshot: () => false, subscribe: () => () => {} };

/** Whether the Vim keys are on (Settings > Keyboard). */
export function useKeysEnabled(): boolean {
  const engine = useEngine();
  const store = engine?.settings;
  return useSyncExternalStore(
    store?.subscribe ?? OFF.subscribe,
    () => store?.getSnapshot().enabled ?? false,
    () => false,
  );
}

/** The mode, or null while the Vim keys are off. */
export function useKeyMode(): Mode | null {
  const engine = useEngine();
  const enabled = useKeysEnabled();
  const mode = useSyncExternalStore(
    engine?.mode.subscribe ?? OFF.subscribe,
    () => engine?.mode.getSnapshot() ?? "NORMAL",
    () => "NORMAL" as Mode,
  );
  return enabled ? mode : null;
}

export interface UseKeysOptions {
  /**
   * The element these keys belong to: they are live only while the focus is inside it, and
   * come before the keys of anything around it. Without one they are the view's keys, live
   * while the component is mounted and no dialog is open. A scope inside a dialog is live
   * while that dialog is the one open.
   */
  readonly scope?: RefObject<HTMLElement | null>;
  /** False leaves the keys unbound without unmounting. Default true. */
  readonly enabled?: boolean;
}

/**
 * Binds `map`'s keys and commands to `handlers` while the component is mounted. Handlers
 * are read on each key, so they may close over the latest props; a key or command without a
 * handler is not bound here (another component may bind it).
 */
export function useKeys<K extends string, C extends string>(
  map: KeyMap<K, C>,
  handlers: KeyHandlers<K, C>,
  options: UseKeysOptions = {},
): void {
  const engine = useEngine();
  const latest = useRef(handlers);
  latest.current = handlers;
  const enabled = useRef(options.enabled ?? true);
  enabled.current = options.enabled ?? true;
  const scope = options.scope;
  const scoped = scope !== undefined;
  useEffect(() => {
    if (engine === null) return;
    return engine.register({
      map: map as unknown as KeyMap,
      handlers: () => latest.current as KeyHandlers<string, string>,
      enabled: () => enabled.current,
      ...(scoped ? { scope: () => scope?.current ?? null } : {}),
    });
  }, [engine, map, scope, scoped]);
}

/**
 * Supplies the rows of a pane that has only the rows near the screen in the page (the
 * conversation): `j`, `k`, `gg`, `G` and counts move through `model`, not the page. Pass
 * null while there is none. The pane is still marked with `paneAttrs`, its drawn rows with
 * `rowAttrs`.
 */
export function useRowModel(pane: RefObject<HTMLElement | null>, model: RowModel | null): void {
  const engine = useEngine();
  const latest = useRef(model);
  latest.current = model;
  useEffect(() => {
    if (engine === null) return;
    return engine.addRowModel(
      () => pane.current,
      () => latest.current,
    );
  }, [engine, pane]);
}

/** What a view can ask of the engine. Everything does nothing while the keys are off. */
export interface KeysApi {
  readonly enabled: boolean;
  /** A short message in the bottom line (`no open request`); `error` draws it as one. */
  say(text: string, options?: { readonly error?: boolean }): void;
  /**
   * Hint mode over `targets` (default: everything on screen that can be clicked or typed
   * into). `onPick` replaces the default (click it, or put the caret in it).
   */
  hint(targets?: readonly HTMLElement[], onPick?: (el: HTMLElement) => void): void;
  /** Opens the help, its filter set to `filter`. */
  openHelp(filter?: string): void;
  /**
   * Opens the command line, as `:` does. For a text field with modes of its own, whose
   * NORMAL mode hears `:` itself; when the line closes the focus goes back to the field.
   */
  openCommand(text?: string): void;
  /**
   * Runs a `:` command as if typed (`run("diff 3")`). This is how a screen asks for what
   * another screen owns: features never import each other, they run each other's commands.
   */
  run(line: string): void;
  /**
   * Moves the cursor into a pane the view has just drawn or changed: to the row the pane
   * remembers, else its first row.
   */
  enterPane(pane: HTMLElement): void;
  /**
   * Puts the cursor on a marked row the view has just drawn or revealed. The engine makes a
   * row focusable when it notices it in the page, which is after the view's own effects run;
   * this does not wait for that.
   */
  focusRow(row: HTMLElement): void;
  /**
   * Leaves a text field as Esc does: the cursor goes back to the row it was on. For a field
   * that takes Esc itself (an editor with modes of its own, leaving its own NORMAL mode);
   * any other field is left by the engine when Esc reaches it unhandled.
   */
  leaveField(field: HTMLElement): void;
  /**
   * For a text field with modes of its own: what the bottom line shows as the mode while
   * the caret is in it ("NORMAL", "VISUAL"), in place of INSERT. The field sets it as its
   * mode changes and passes null when it loses the focus.
   */
  showFieldMode(label: string | null): void;
}

/** The engine's actions for views. */
export function useKeyEngine(): KeysApi {
  const engine = useEngine();
  const enabled = useKeysEnabled();
  return useMemo<KeysApi>(() => {
    if (engine === null || !enabled) {
      return {
        enabled: false,
        say: () => {},
        hint: () => {},
        openHelp: () => {},
        openCommand: () => {},
        run: () => {},
        enterPane: () => {},
        focusRow: () => {},
        leaveField: () => {},
        showFieldMode: () => {},
      };
    }
    return {
      enabled: true,
      say: (text, options) => engine.say(text, options),
      hint: (targets, onPick) => engine.hint(targets, onPick),
      openHelp: (filter) => engine.openHelp(filter),
      openCommand: (text) => engine.openCommand(text),
      run: (line) => engine.run(line),
      enterPane: (pane) => engine.enterPane(pane),
      focusRow: (row) => engine.focusRow(row),
      leaveField: (field) => engine.leaveField(field),
      showFieldMode: (label) => engine.fieldMode.set(label),
    };
  }, [engine, enabled]);
}

/**
 * The bottom line's slot, to portal into (`createPortal(strip, slot)`), or null while the
 * keys are off and there is no bottom line: then draw the content in its usual place.
 */
export function useBottomLineSlot(): HTMLElement | null {
  const engine = useEngine();
  const enabled = useKeysEnabled();
  const slot = useSyncExternalStore(
    engine?.slot.subscribe ?? OFF.subscribe,
    () => engine?.slot.getSnapshot() ?? null,
    () => null,
  );
  return enabled ? slot : null;
}

/**
 * Marks a pane: spread on its element (`<div {...paneAttrs("timeline")}>`). Where panes stand
 * side by side, `primary` marks the one the keys act on while the focus is on the main area
 * itself, as it is when the screen opens (the page, next to a list of pages).
 */
export function paneAttrs(
  name: string,
  options: { readonly primary?: boolean } = {},
): Record<string, string> {
  return options.primary === true
    ? { [KEY_ATTRS.pane]: name, [KEY_ATTRS.primary]: "" }
    : { [KEY_ATTRS.pane]: name };
}

/** Marks a row of a pane with its stable id: `<li {...rowAttrs(item.id)}>`. */
export function rowAttrs(
  id: string,
  options: { readonly copy?: string } = {},
): Record<string, string> {
  return {
    [KEY_ATTRS.row]: id,
    ...(options.copy !== undefined ? { [KEY_ATTRS.copy]: options.copy } : {}),
  };
}

/** Marks the view's prompt, the field `i` and `gi` go to. */
export const promptAttrs: Readonly<Record<string, string>> = { [KEY_ATTRS.prompt]: "" };

/** Marks what Enter on a row clicks (inside the row), when it is not the row's first link. */
export const activateAttrs: Readonly<Record<string, string>> = { [KEY_ATTRS.activate]: "" };
