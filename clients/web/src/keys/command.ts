// The command line's logic (`:`), apart from its drawing: finding the command a line names,
// and completing names and arguments with Tab.

import { NUMBER_COMMAND } from "./catalog";
import { type LiveCommand, splitCommand } from "./registry";

/** The command line while it is open. */
export interface CommandLineState {
  readonly text: string;
  /** The element that had the focus before `:`. */
  readonly context: HTMLElement | null;
  /** The completion list, while one is shown. */
  readonly completion: CompletionState | null;
}

export interface CompletionState {
  readonly items: readonly string[];
  /** The item in the line, or -1 while the line holds what was typed. */
  readonly index: number;
  /** The line before the word being completed. */
  readonly base: string;
}

/**
 * The live commands a name means: those with exactly that name, else those whose name it
 * uniquely begins (`:set` is `:settings`), first to try first.
 */
export function findCommands(name: string, commands: readonly LiveCommand[]): LiveCommand[] {
  const exact = commands.filter((c) => c.name === name);
  if (exact.length > 0 || name === NUMBER_COMMAND || name === "") return exact;
  const names = new Set(commands.filter((c) => c.name.startsWith(name)).map((c) => c.name));
  if (names.size !== 1) return [];
  const [only] = names;
  return commands.filter((c) => c.name === only);
}

/** Splits arguments into words; a trailing space starts an empty word. */
export function argWords(args: string, trailingSpace: boolean): string[] {
  const words = args.split(/\s+/).filter((w) => w !== "");
  if (trailingSpace || words.length === 0) words.push("");
  return words;
}

/** What Tab can put in place of the word being typed: where that word starts, and the choices. */
export function completionsFor(
  text: string,
  commands: readonly LiveCommand[],
): { start: number; items: string[] } {
  const trimmed = text.replace(/^\s+/, "");
  const lead = text.length - trimmed.length;
  if (!/\s/.test(trimmed)) {
    const names = Array.from(new Set(commands.map((c) => c.name)))
      .filter((n) => n !== NUMBER_COMMAND && n.startsWith(trimmed))
      .sort();
    return { start: lead, items: names };
  }
  const { name, args } = splitCommand(trimmed);
  const found = findCommands(name, commands).find((c) => c.complete !== undefined);
  if (found?.complete === undefined) return { start: text.length, items: [] };
  const argv = argWords(args, /\s$/.test(trimmed));
  const word = argv[argv.length - 1] ?? "";
  let all: readonly string[];
  try {
    all = found.complete(argv);
  } catch {
    all = [];
  }
  const lower = word.toLowerCase();
  const items = Array.from(new Set(all)).filter((c) => c.toLowerCase().startsWith(lower));
  return { start: text.length - word.length, items };
}

/** The longest beginning all of `items` share. */
export function commonPrefix(items: readonly string[]): string {
  const [first, ...rest] = items;
  if (first === undefined) return "";
  let n = first.length;
  for (const item of rest) {
    let i = 0;
    while (i < n && i < item.length && item[i] === first[i]) i++;
    n = i;
  }
  return first.slice(0, n);
}

/**
 * One press of Tab (or Shift+Tab, `back`): completes the word being typed. One choice fills
 * it in with a space after it; several fill in what they share and then go round them.
 */
export function complete(
  state: CommandLineState,
  commands: readonly LiveCommand[],
  back: boolean,
): CommandLineState {
  const shown = state.completion;
  if (shown !== null && shown.items.length > 0) {
    const n = shown.items.length;
    const index = shown.index < 0 ? (back ? n - 1 : 0) : (shown.index + (back ? n - 1 : 1)) % n;
    return {
      ...state,
      text: shown.base + (shown.items[index] as string),
      completion: { ...shown, index },
    };
  }
  const { start, items } = completionsFor(state.text, commands);
  const base = state.text.slice(0, start);
  const word = state.text.slice(start);
  if (items.length === 0) return state;
  if (items.length === 1) return { ...state, text: `${base}${items[0]} `, completion: null };
  const shared = commonPrefix(items);
  if (shared.length > word.length) {
    return { ...state, text: base + shared, completion: { items, index: -1, base } };
  }
  const index = back ? items.length - 1 : 0;
  return { ...state, text: base + (items[index] as string), completion: { items, index, base } };
}
