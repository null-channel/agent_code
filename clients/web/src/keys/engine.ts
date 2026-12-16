// The key engine: one keydown listener on the window, in the capture phase, so it sees each
// key before the page's own handlers (and before `Dialog`, which listens on the document).
// It takes a key only in NORMAL (or HINT), and only one that a live binding wants:
//
// - nothing while the caret is in a text field or an input method composes (INSERT), nor in
//   a menu, list box, tree or grid, which keep their own keys;
// - nothing held with Alt or Super/Command, nothing a handler already took
//   (`defaultPrevented`), never Tab;
// - on a focused button, link, checkbox or select, Enter, Space and the arrows stay its own;
// - while a modal dialog is open only the dialog's keys are live, and Escape is the dialog's.
//
// A second listener, in the bubble phase, sees Escape last: in a text field that nothing
// else used it for (a list closed, a dialog closed), it leaves the field for NORMAL.

import { ValueStore } from "@agentcode/client";
import { catalogMaps, type KeyMap, NUMBER_COMMAND } from "./catalog";
import { type CommandLineState, complete, findCommands } from "./command";
import { Cursor, type RowModel } from "./cursor";
import { inWidget, isControl, paneOf, rowOf, takesText, topModal } from "./dom";
import { HeldPrefix } from "./held-prefix";
import { activateHint, HINT_ALPHABET, type HintTarget, hintTargets, labelTargets } from "./hint";
import { enterPane, focusRow, type ListEnv, leaveField } from "./list";
import { ModeStore } from "./mode";
import { type KeyToken, showKeys, tokenOf } from "./notation";
import { type FeedResult, SequenceParser } from "./parser";
import {
  type EngineWhere,
  type KeyHandlers,
  KeyRegistry,
  type LiveBinding,
  type Registration,
  type Say,
  splitCommand,
  startsWith,
} from "./registry";
import { KeySettingsStore } from "./settings";

/** What the bottom line and the overlays draw. */
export interface KeyUi {
  /** The keys typed so far, as shown. */
  readonly pending: string;
  readonly message: { readonly text: string; readonly error: boolean } | null;
  readonly command: CommandLineState | null;
  readonly hint: { readonly targets: readonly HintTarget[]; readonly typed: string } | null;
  readonly help: { readonly filter: string; readonly context: HTMLElement | null } | null;
  /** What can follow the keys typed so far, while that list is shown. */
  readonly whichKey: readonly { readonly keys: string; readonly help: string }[] | null;
}

const IDLE: KeyUi = {
  pending: "",
  message: null,
  command: null,
  hint: null,
  help: null,
  whichKey: null,
};

/** On a focused control these keys stay the control's. */
const CONTROL_KEYS = new Set(["<CR>", "<Space>", "<Up>", "<Down>", "<Left>", "<Right>"]);

/** How long a prefix waits before the list of what can follow shows (when switched on). */
export const WHICH_KEY_DELAY_MS = 600;
/** How long a message stays when no key replaces it. */
export const MESSAGE_MS = 6000;

export class KeyEngine {
  readonly settings: KeySettingsStore;
  readonly mode = new ModeStore();
  readonly registry = new KeyRegistry();
  readonly cursor = new Cursor();
  readonly held = new HeldPrefix();
  readonly ui = new ValueStore<KeyUi>(IDLE);
  /** The bottom line's slot element, while the bottom line is drawn. */
  readonly slot = new ValueStore<HTMLElement | null>(null);
  /** The mode a focused text field with modes of its own reports (see `showFieldMode`). */
  readonly fieldMode = new ValueStore<string | null>(null);
  private readonly parser = new SequenceParser<LiveBinding>();
  private hintPick: ((el: HTMLElement) => void) | null = null;
  private whichTimer: ReturnType<typeof setTimeout> | null = null;
  private messageTimer: ReturnType<typeof setTimeout> | null = null;
  private messageSeq = 0;
  private history: string[] = [];

  constructor(storage: Storage | null) {
    this.settings = new KeySettingsStore(storage);
  }

  readonly say: Say = (text, options) => {
    this.messageSeq++;
    this.patch({ message: { text, error: options?.error === true } });
    if (this.messageTimer !== null) clearTimeout(this.messageTimer);
    const seq = this.messageSeq;
    this.messageTimer = setTimeout(() => {
      if (seq === this.messageSeq) this.patch({ message: null });
    }, MESSAGE_MS);
  };

  /** What the list keys need. */
  readonly env: ListEnv = { cursor: this.cursor, say: this.say };

  enabled(): boolean {
    return this.settings.getSnapshot().enabled;
  }

  private patch(change: Partial<KeyUi>): void {
    this.ui.set({ ...this.ui.getSnapshot(), ...change });
  }

  /**
   * Listens to the window while the keys are switched on, until the returned function is
   * called. The engine's own keys are added by the caller (`installBuiltins`).
   */
  attach(win: Window): () => void {
    let detachLive: (() => void) | null = null;
    const sync = () => {
      const on = this.enabled();
      if (on && detachLive === null) {
        const offMode = this.mode.attach(win);
        const offCursor = this.cursor.attach(win);
        const offHeld = this.held.attach(win, () => this.dropPending());
        win.addEventListener("keydown", this.onKeyDown, true);
        win.addEventListener("keydown", this.onKeyDownLate);
        detachLive = () => {
          win.removeEventListener("keydown", this.onKeyDown, true);
          win.removeEventListener("keydown", this.onKeyDownLate);
          offHeld();
          offCursor();
          offMode();
        };
      } else if (!on && detachLive !== null) {
        detachLive();
        detachLive = null;
        this.reset();
      }
    };
    const unsubscribe = this.settings.subscribe(sync);
    sync();
    return () => {
      unsubscribe();
      detachLive?.();
      detachLive = null;
      this.reset();
    };
  }

  /** Stops the timers (the app is going away). */
  dispose(): void {
    this.reset();
    if (this.messageTimer !== null) clearTimeout(this.messageTimer);
    this.messageTimer = null;
  }

  /** Closes everything open and forgets what was half typed. */
  private reset(): void {
    this.parser.reset();
    this.clearWhichKey();
    this.hintPick = null;
    this.mode.setHint(false);
    this.mode.setCommand(false);
    this.ui.set(IDLE);
  }

  /** Adds a registration (see `KeyRegistry`); returns its removal. */
  register(reg: Omit<Registration, "seq">): () => void {
    return this.registry.add(reg);
  }

  /** Adds one of the engine's own maps, live `where`. */
  registerOwn(map: KeyMap, handlers: KeyHandlers<string, string>, where: EngineWhere): () => void {
    return this.registry.add({ map, handlers: () => handlers, enabled: () => true, engine: where });
  }

  /** Registers a pane's row model; returns its removal. */
  addRowModel(pane: () => HTMLElement | null, model: () => RowModel | null): () => void {
    return this.cursor.addModel(pane, model);
  }

  private take(e: KeyboardEvent): void {
    e.preventDefault();
    e.stopPropagation();
  }

  private readonly onKeyDown = (e: KeyboardEvent): void => {
    if (e.isComposing || e.keyCode === 229 || this.mode.isComposing()) return;
    if (this.held.consume(e)) {
      this.take(e);
      return;
    }
    // Ctrl-[ is Escape everywhere: sent on as one, so dialogs, menus and lists close on it.
    if (e.key === "[" && e.ctrlKey && !e.altKey && !e.metaKey && e.target instanceof Node) {
      this.take(e);
      e.target.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
      );
      return;
    }
    const ui = this.ui.getSnapshot();
    if (ui.hint !== null) {
      this.hintKey(e);
      return;
    }
    // The command line's field handles its own keys.
    if (ui.command !== null) return;
    const token = tokenOf(e);
    if (token === null || e.defaultPrevented) return;
    if (token === "<Tab>") {
      this.dropPending();
      return;
    }
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (takesText(active) || inWidget(active)) return;
    if (token === "<Esc>" && this.parser.isPending()) {
      // Half-typed keys go first.
      this.take(e);
      this.dropPending();
      return;
    }
    if (isControl(active) && CONTROL_KEYS.has(token)) {
      this.dropPending();
      return;
    }
    const modal = topModal();
    // Escape is the dialog's while one is open; elsewhere a view may bind it (leaving a card).
    if (token === "<Esc>" && modal !== null) return;
    const bindings = this.registry.bindings(this.registry.live(active, modal));
    const pane = paneOf(active, modal);
    const row = rowOf(active, pane);
    const seq = this.messageSeq;
    const run = (binding: LiveBinding, count: number | null): boolean => {
      try {
        const ok = binding.run({ count, target: active, row, pane, say: this.say });
        return ok !== false;
      } catch (err) {
        this.say(err instanceof Error ? err.message : String(err), { error: true });
        return true;
      }
    };
    let result: FeedResult;
    if (token === "<Esc>") {
      const ran = this.match(bindings, ["<Esc>"]).exact.some((b) => run(b, null));
      result = { kind: ran ? "ran" : "none" };
    } else {
      result = this.parser.feed(token, (keys) => this.match(bindings, keys), run);
    }
    if (result.kind === "none") return;
    if (result.kind === "pending" && token === "g" && !e.repeat) this.held.press(token);
    this.take(e);
    if (result.kind === "ran" && seq === this.messageSeq && ui.message !== null) {
      this.patch({ message: null });
    }
    this.showPending(bindings);
  };

  private readonly onKeyDownLate = (e: KeyboardEvent): void => {
    if (e.defaultPrevented || e.isComposing || this.mode.isComposing()) return;
    if (tokenOf(e) !== "<Esc>") return;
    const ui = this.ui.getSnapshot();
    if (ui.command !== null || ui.hint !== null) return;
    const active = document.activeElement;
    if (!(active instanceof HTMLElement) || !takesText(active)) return;
    // Not marked handled: this listener is the last to hear the key anyway.
    leaveField(this.env, active, topModal());
  };

  private match(bindings: readonly LiveBinding[], keys: readonly KeyToken[]) {
    const exact: LiveBinding[] = [];
    let longer = false;
    for (const b of bindings) {
      if (!startsWith(b.tokens, keys)) continue;
      if (b.tokens.length === keys.length) exact.push(b);
      else longer = true;
    }
    return { exact, longer };
  }

  private dropPending(): void {
    if (!this.parser.isPending()) return;
    this.parser.reset();
    this.clearWhichKey();
    this.patch({ pending: "", whichKey: null });
  }

  private clearWhichKey(): void {
    if (this.whichTimer !== null) clearTimeout(this.whichTimer);
    this.whichTimer = null;
  }

  private showPending(bindings: readonly LiveBinding[]): void {
    const pending = this.parser.pending();
    this.clearWhichKey();
    const counted = /^[0-9]+$/.test(pending[0] ?? "");
    const shown = counted ? `${pending[0]}${showKeys(pending.slice(1))}` : showKeys(pending);
    this.patch({ pending: shown, whichKey: null });
    if (!this.parser.isPending() || !this.settings.getSnapshot().whichKey) return;
    // The count is not part of what the bindings start with.
    const keys = counted ? pending.slice(1) : pending;
    if (keys.length === 0) return;
    this.whichTimer = setTimeout(() => {
      const seen = new Set<string>();
      const list: { keys: string; help: string }[] = [];
      for (const b of bindings) {
        if (b.tokens.length <= keys.length || !startsWith(b.tokens, keys)) continue;
        const rest = showKeys(b.tokens.slice(keys.length));
        if (seen.has(rest)) continue;
        seen.add(rest);
        const doc = (b.reg.map.keys as Record<string, { help: string }>)[b.key];
        list.push({ keys: rest, help: doc?.help ?? "" });
      }
      this.patch({ whichKey: list });
    }, WHICH_KEY_DELAY_MS);
  }

  // Hint mode.

  /**
   * Starts hint mode over `targets` (default: everything that can be clicked or typed into,
   * in the open dialog or else the page). `onPick` replaces the default activation.
   */
  hint(targets?: readonly HTMLElement[], onPick?: (el: HTMLElement) => void): void {
    if (!this.enabled()) return;
    const list = targets ?? hintTargets(topModal() ?? document.body);
    if (list.length === 0) {
      this.say("Nothing to choose here");
      return;
    }
    this.dropPending();
    this.hintPick = onPick ?? null;
    this.patch({ hint: { targets: labelTargets(list), typed: "" }, message: null });
    this.mode.setHint(true);
  }

  /** Ends hint mode without choosing. */
  cancelHint(): void {
    if (this.ui.getSnapshot().hint === null) return;
    this.hintPick = null;
    this.patch({ hint: null, pending: "" });
    this.mode.setHint(false);
  }

  private hintKey(e: KeyboardEvent): void {
    const token = tokenOf(e);
    if (token === null) return;
    this.take(e);
    const hint = this.ui.getSnapshot().hint;
    if (hint === null) return;
    if (token === "<Esc>") {
      this.cancelHint();
      return;
    }
    let typed = hint.typed;
    if (token === "<BS>") typed = typed.slice(0, -1);
    else if (token.length === 1 && HINT_ALPHABET.includes(token.toLowerCase())) {
      typed += token.toLowerCase();
    } else return;
    const left = hint.targets.filter((t) => t.label.startsWith(typed));
    if (left.length === 0) return;
    const only = left[0];
    if (left.length === 1 && only !== undefined && only.label === typed) {
      const pick = this.hintPick;
      this.cancelHint();
      if (pick !== null) pick(only.el);
      else activateHint(only.el);
      return;
    }
    this.patch({ hint: { ...hint, typed }, pending: typed });
  }

  // The help.

  openHelp(filter = ""): void {
    if (!this.enabled()) return;
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    this.patch({ help: { filter, context: active } });
  }

  closeHelp(): void {
    this.patch({ help: null });
  }

  /** The maps live for the focus on `context`, first the views', then the engine's. */
  liveMaps(context: Element | null): KeyMap[] {
    const seen = new Set<number>();
    const out: KeyMap[] = [];
    const modal = context?.closest<HTMLElement>('[aria-modal="true"]') ?? null;
    for (const reg of this.registry.live(context, modal)) {
      if (seen.has(reg.map.id)) continue;
      seen.add(reg.map.id);
      out.push(reg.map);
    }
    return out;
  }

  /** Every map, for the key list. */
  allMaps(): readonly KeyMap[] {
    return catalogMaps();
  }

  // The command line.

  openCommand(text = ""): void {
    if (!this.enabled()) return;
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    this.dropPending();
    this.patch({ command: { text, context: active, completion: null }, message: null });
    this.mode.setCommand(true);
  }

  setCommandText(text: string): void {
    const command = this.ui.getSnapshot().command;
    if (command !== null) this.patch({ command: { ...command, text, completion: null } });
  }

  private liveCommands(context: Element | null) {
    return this.registry.commands(this.registry.live(context, topModal()));
  }

  completeCommand(back: boolean): void {
    const command = this.ui.getSnapshot().command;
    if (command === null) return;
    this.patch({ command: complete(command, this.liveCommands(command.context), back) });
  }

  /** Esc in the command line: closes the completion list, else the line. */
  escapeCommand(): void {
    const command = this.ui.getSnapshot().command;
    if (command === null) return;
    if (command.completion !== null) this.patch({ command: { ...command, completion: null } });
    else this.closeCommand();
  }

  /** The command typed `back` steps ago (Up and Down in the command line). */
  historyEntry(back: number): string | null {
    return this.history[this.history.length - back] ?? null;
  }

  /** Closes the command line; the focus goes back where it was unless `restoreFocus` is false. */
  closeCommand(restoreFocus = true): void {
    const command = this.ui.getSnapshot().command;
    if (command === null) return;
    this.patch({ command: null });
    this.mode.setCommand(false);
    const back = command.context;
    if (restoreFocus && back?.isConnected && back !== document.body) {
      back.focus({ preventScroll: true });
    }
  }

  /** Enter in the command line: runs the line's command. */
  runCommand(): void {
    const command = this.ui.getSnapshot().command;
    if (command === null) return;
    const line = command.text.trim();
    this.closeCommand();
    if (line === "") return;
    if (this.history[this.history.length - 1] !== line) this.history.push(line);
    if (this.history.length > 50) this.history.shift();
    this.execute(line, command.context);
  }

  /**
   * Runs a command line as if it had been typed (`run("diff 3")`): how one screen asks for
   * what another screen's command does, without the two knowing each other. Not kept in the
   * history.
   */
  run(line: string): void {
    if (!this.enabled()) return;
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const text = line.trim();
    if (text !== "") this.execute(text, active);
  }

  /**
   * Moves the cursor into `pane` (a marked pane, or an element holding rows): to the row it
   * was on, else its first row. For a view that has just drawn the pane: rows are made
   * focusable here, so nothing has to wait for the engine to notice them.
   */
  enterPane(pane: HTMLElement): void {
    if (!this.enabled()) return;
    void enterPane(this.env, pane);
  }

  /** Leaves the text field `field` as Esc does: the cursor goes back to where it was. */
  leaveField(field: HTMLElement): void {
    if (this.enabled()) leaveField(this.env, field, topModal());
  }

  /** Puts the cursor on `row`, a marked row the view has just drawn or revealed. */
  focusRow(row: HTMLElement): void {
    if (this.enabled()) focusRow(this.env, row);
  }

  private execute(line: string, context: HTMLElement | null): void {
    const { name, args } = splitCommand(line);
    const found = findCommands(name, this.liveCommands(context));
    const argv = args === "" ? [] : args.split(/\s+/);
    for (const c of found) {
      let result: ReturnType<typeof c.run>;
      try {
        result = c.run({ args, argv, target: context, say: this.say });
      } catch (err) {
        this.say(err instanceof Error ? err.message : String(err), { error: true });
        return;
      }
      if (result === false) continue;
      if (result instanceof Promise) {
        result.catch((err: unknown) =>
          this.say(err instanceof Error ? err.message : String(err), { error: true }),
        );
      }
      return;
    }
    const known = catalogMaps().some((m) => Object.hasOwn(m.commands, name));
    const shown = name === NUMBER_COMMAND ? args : name;
    this.say(known ? `Not available here: :${shown}` : `Not a command: :${shown}`, {
      error: true,
    });
  }
}
