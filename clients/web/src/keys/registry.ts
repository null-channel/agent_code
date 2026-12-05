// The live bindings: key maps bound to handlers by mounted components (`useKeys`), and the
// engine's own. Which are live depends on where the focus is:
//
// - a registration with a scope element is live while the focus is inside that element;
// - one without is live while its component is mounted (a view's keys);
// - while a modal dialog is open only registrations scoped inside the dialog are live, and
//   the engine's keys that are meant for dialogs.
//
// The first to try: the deepest scope holding the focus, then views (the latest mounted
// first), then the engine's own keys. A handler that declines lets the next one try.

import { type CommandDoc, type KeyMap, NUMBER_COMMAND } from "./catalog";
import type { KeyToken } from "./notation";

/** Shows a short message in the bottom line. */
export type Say = (text: string, options?: { readonly error?: boolean }) => void;

/** What a key's handler gets. */
export interface KeyContext {
  /** The count typed before the keys (`5j`: 5), or null. */
  readonly count: number | null;
  /** The focused element when the key was typed (the cursor). */
  readonly target: HTMLElement | null;
  /** The row under the cursor (`data-keys-row`), if any. */
  readonly row: HTMLElement | null;
  /** The pane holding the cursor (`data-keys-pane`, or the open dialog), if any. */
  readonly pane: HTMLElement | null;
  readonly say: Say;
}

/** Runs a key. Return `false` to decline it: the next binding of the same keys tries. */
export type KeyRun = (ctx: KeyContext) => unknown;

/** A key's handler, optionally bound only while `when` holds. */
export type KeyHandler = KeyRun | { readonly when?: () => boolean; readonly run: KeyRun };

/** What a `:` command's handler gets. */
export interface CommandContext {
  /** Everything after the command's name, trimmed (for `<number>`: the number). */
  readonly args: string;
  /** `args` split on white space. */
  readonly argv: readonly string[];
  /** The element that had the focus before `:` was typed. */
  readonly target: HTMLElement | null;
  readonly say: Say;
}

/** Runs a command. Return `false` to decline it; a rejected promise is shown as an error. */
export type CommandRun = (ctx: CommandContext) => unknown;

export type CommandHandler =
  | CommandRun
  | {
      readonly when?: () => boolean;
      readonly run: CommandRun;
      /**
       * Candidates for the argument being typed: `argv` holds the arguments so far, the last
       * one the word being completed ("" after a space). Return every value that fits the
       * earlier arguments; the engine keeps those starting with the word.
       */
      readonly complete?: (argv: readonly string[]) => readonly string[];
    };

/** The handlers for a map's keys and commands; a key without one is not bound here. */
export interface KeyHandlers<K extends string, C extends string> {
  readonly keys?: { readonly [P in K]?: KeyHandler };
  readonly commands?: { readonly [P in C]?: CommandHandler };
}

/** Where an engine registration is live. */
export type EngineWhere = "page" | "dialog" | "both";

export interface Registration {
  readonly map: KeyMap;
  readonly handlers: () => KeyHandlers<string, string>;
  /** The element the registration is scoped to, or undefined for a view's keys. */
  readonly scope?: () => HTMLElement | null;
  /** Whether it is live at all now. */
  readonly enabled: () => boolean;
  /** Set for the engine's own keys. */
  readonly engine?: EngineWhere;
  /** Mount order; later first among views. */
  readonly seq: number;
}

export interface LiveBinding {
  readonly tokens: readonly KeyToken[];
  readonly run: KeyRun;
  readonly reg: Registration;
  readonly key: string;
}

export interface LiveCommand {
  readonly name: string;
  readonly doc: CommandDoc;
  readonly run: CommandRun;
  readonly complete?: (argv: readonly string[]) => readonly string[];
  readonly reg: Registration;
}

function depth(el: Element): number {
  let d = 0;
  for (let at = el.parentElement; at !== null; at = at.parentElement) d++;
  return d;
}

function passes(when: (() => boolean) | undefined): boolean {
  if (when === undefined) return true;
  try {
    return when();
  } catch {
    return false;
  }
}

export class KeyRegistry {
  private readonly regs = new Set<Registration>();
  private seq = 0;
  private readonly listeners = new Set<() => void>();

  add(reg: Omit<Registration, "seq">): () => void {
    const full: Registration = { ...reg, seq: ++this.seq };
    this.regs.add(full);
    this.changed();
    return () => {
      this.regs.delete(full);
      this.changed();
    };
  }

  /** Called when registrations come or go (the help redraws). */
  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private changed(): void {
    for (const l of this.listeners) l();
  }

  /** The live registrations for the focus on `active`, first to try first. */
  live(active: Element | null, modal: HTMLElement | null): Registration[] {
    const scoped: { reg: Registration; depth: number }[] = [];
    const views: Registration[] = [];
    const engine: Registration[] = [];
    for (const reg of this.regs) {
      if (!reg.enabled()) continue;
      if (reg.engine !== undefined) {
        const where = reg.engine;
        if (where === "both" || (where === "dialog") === (modal !== null)) engine.push(reg);
        continue;
      }
      if (reg.scope === undefined) {
        if (modal === null) views.push(reg);
        continue;
      }
      const el = reg.scope();
      if (el === null || !el.isConnected || active === null || !el.contains(active)) continue;
      if (modal !== null && !modal.contains(el)) continue;
      scoped.push({ reg, depth: depth(el) });
    }
    scoped.sort((a, b) => b.depth - a.depth || b.reg.seq - a.reg.seq);
    views.sort((a, b) => b.seq - a.seq);
    return [...scoped.map((s) => s.reg), ...views, ...engine];
  }

  /** The live key bindings, first to try first, with `when` checked. */
  bindings(regs: readonly Registration[]): LiveBinding[] {
    const out: LiveBinding[] = [];
    for (const reg of regs) {
      const handlers = reg.handlers().keys ?? {};
      for (const [key, handler] of Object.entries(handlers)) {
        const tokens = (reg.map.tokens as Record<string, readonly KeyToken[]>)[key];
        if (handler === undefined || tokens === undefined) continue;
        if (typeof handler === "function") {
          out.push({ tokens, run: handler, reg, key });
        } else if (passes(handler.when)) {
          out.push({ tokens, run: handler.run, reg, key });
        }
      }
    }
    return out;
  }

  /** The live commands, first to try first, with `when` checked. */
  commands(regs: readonly Registration[]): LiveCommand[] {
    const out: LiveCommand[] = [];
    for (const reg of regs) {
      const handlers = reg.handlers().commands ?? {};
      for (const [name, handler] of Object.entries(handlers)) {
        const doc = (reg.map.commands as Record<string, CommandDoc>)[name];
        if (handler === undefined || doc === undefined) continue;
        if (typeof handler === "function") {
          out.push({ name, doc, run: handler, reg });
        } else if (passes(handler.when)) {
          out.push({
            name,
            doc,
            run: handler.run,
            reg,
            ...(handler.complete !== undefined ? { complete: handler.complete } : {}),
          });
        }
      }
    }
    return out;
  }

  /** All registrations (for the help). */
  all(): readonly Registration[] {
    return Array.from(this.regs);
  }
}

/** Whether `tokens` starts with `prefix`. */
export function startsWith(tokens: readonly KeyToken[], prefix: readonly KeyToken[]): boolean {
  if (prefix.length > tokens.length) return false;
  return prefix.every((t, i) => tokens[i] === t);
}

/** Splits a command line into its command's name and arguments. */
export function splitCommand(line: string): { name: string; args: string } {
  const text = line.trim();
  if (/^[0-9]+$/.test(text)) return { name: NUMBER_COMMAND, args: text };
  const m = /^(\S+)\s*(.*)$/.exec(text);
  return m === null ? { name: "", args: "" } : { name: m[1] as string, args: (m[2] ?? "").trim() };
}
