// Key maps: what a view's keys and `:` commands are called and what the help says of them,
// declared once at module level with `defineKeys`. A map is only words; a component binds
// it to handlers with `useKeys` while it is mounted. Every map defined in the build is in
// the catalog, so the help and Settings > Keyboard can list all of them, mounted or not.

import { type KeyToken, parseKeys } from "./notation";

/** What the help says about a key. */
export interface KeyDoc {
  /** One short line: what the key does. */
  readonly help: string;
  /**
   * A browser keeps this key for itself (`<C-w>` closes the tab); it works in the desktop
   * app, and the help says so.
   */
  readonly browser?: boolean;
}

/** What the help says about a `:` command. */
export interface CommandDoc {
  /** One short line: what the command does. */
  readonly help: string;
  /** Its arguments as the help shows them: `[7d|30d|all]`, `<key> [value]`. */
  readonly args?: string;
}

/** A section of keys and commands, defined once. `K` and `C` are its key and command names. */
export interface KeyMap<K extends string = string, C extends string = string> {
  /** Unique per map in this page. */
  readonly id: number;
  /** The help's heading for these keys, such as "Conversation". */
  readonly section: string;
  readonly keys: Readonly<Record<K, KeyDoc>>;
  readonly commands: Readonly<Record<C, CommandDoc>>;
  /** Each key's tokens. */
  readonly tokens: Readonly<Record<K, readonly KeyToken[]>>;
}

export interface KeyMapDefinition<K extends string, C extends string> {
  readonly section: string;
  /** Keys in Vim notation (`j`, `gg`, `]s`, `<C-w>h`, `<CR>`), each with its help. */
  readonly keys?: Readonly<Record<K, string | KeyDoc>>;
  /**
   * `:` commands by name (lowercase letters, digits and `-`), each with its help. The name
   * `<number>` stands for a line that is only a number (`:12`).
   */
  readonly commands?: Readonly<Record<C, string | CommandDoc>>;
}

/** The command name that matches a line made of digits only. */
export const NUMBER_COMMAND = "<number>";

const catalog: KeyMap[] = [];
let nextId = 1;

/**
 * Defines a key map and adds it to the catalog. Call it at module level, once per map:
 *
 *     export const KEYS = defineKeys({
 *       section: "Conversation",
 *       keys: { "]]": "Next turn", "[[": "Previous turn" },
 *       commands: { diff: { args: "[turn]", help: "The Changes tab" } },
 *     });
 */
export function defineKeys<const K extends string = never, const C extends string = never>(
  definition: KeyMapDefinition<K, C>,
): KeyMap<K, C> {
  const keys = {} as Record<K, KeyDoc>;
  const tokens = {} as Record<K, readonly KeyToken[]>;
  for (const [k, doc] of Object.entries(definition.keys ?? {}) as [K, string | KeyDoc][]) {
    const parsed = parseKeys(k);
    if (parsed.length === 0) throw new Error(`defineKeys: empty key in "${definition.section}"`);
    keys[k] = typeof doc === "string" ? { help: doc } : doc;
    tokens[k] = parsed;
  }
  const commands = {} as Record<C, CommandDoc>;
  for (const [c, doc] of Object.entries(definition.commands ?? {}) as [C, string | CommandDoc][]) {
    if (c !== NUMBER_COMMAND && !/^[a-z][a-z0-9-]*$/.test(c)) {
      throw new Error(`defineKeys: bad command name "${c}" in "${definition.section}"`);
    }
    commands[c] = typeof doc === "string" ? { help: doc } : doc;
  }
  const map: KeyMap<K, C> = { id: nextId++, section: definition.section, keys, commands, tokens };
  catalog.push(map as unknown as KeyMap);
  return map;
}

/** Every map defined so far, in the order they were defined. */
export function catalogMaps(): readonly KeyMap[] {
  return catalog;
}
