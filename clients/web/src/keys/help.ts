// The key list, built from the key maps: the help (`?`) puts the maps live where the cursor
// is first, then every other map in the build; Settings > Keyboard lists them all. Maps
// with the same section title are shown as one section.

import type { KeyMap } from "./catalog";
import { showKeys } from "./notation";

export interface HelpEntry {
  readonly keys: string;
  readonly help: string;
  /** A browser keeps this key; it works in the desktop app. */
  readonly browser: boolean;
}

export interface HelpCommand {
  readonly name: string;
  readonly args: string;
  readonly help: string;
}

export interface HelpSection {
  readonly title: string;
  /** Live where the cursor is. */
  readonly here: boolean;
  readonly keys: readonly HelpEntry[];
  readonly commands: readonly HelpCommand[];
}

/**
 * The sections for `live` maps (first to try first) followed by the rest of `all`. A
 * command defined by several maps is listed once: from a view's map rather than the
 * engine's (`own`), which a view may extend (`:usage` with arguments).
 */
export function helpSections(
  live: readonly KeyMap[],
  all: readonly KeyMap[],
  own: ReadonlySet<number>,
): HelpSection[] {
  const liveIds = new Set(live.map((m) => m.id));
  const ordered = [...live, ...all.filter((m) => !liveIds.has(m.id))];
  // Which map lists each command: the first view map naming it, else the first map.
  const commandFrom = new Map<string, number>();
  for (const pass of [false, true]) {
    for (const m of ordered) {
      if (own.has(m.id) !== pass) continue;
      for (const name of Object.keys(m.commands)) {
        if (!commandFrom.has(name)) commandFrom.set(name, m.id);
      }
    }
  }
  const sections: {
    title: string;
    here: boolean;
    keys: HelpEntry[];
    commands: HelpCommand[];
  }[] = [];
  for (const m of ordered) {
    const here = liveIds.has(m.id);
    let section = sections.find((s) => s.title === m.section && s.here === here);
    if (section === undefined) {
      section = { title: m.section, here, keys: [], commands: [] };
      sections.push(section);
    }
    for (const [k, doc] of Object.entries(m.keys)) {
      const keys = showKeys(k);
      if (section.keys.some((e) => e.keys === keys && e.help === doc.help)) continue;
      section.keys.push({ keys, help: doc.help, browser: doc.browser === true });
    }
    for (const [name, doc] of Object.entries(m.commands)) {
      if (commandFrom.get(name) !== m.id) continue;
      section.commands.push({ name, args: doc.args ?? "", help: doc.help });
    }
  }
  return sections.filter((s) => s.keys.length > 0 || s.commands.length > 0);
}

/** The sections, keeping entries whose keys, command or words contain `filter`. */
export function filterSections(sections: readonly HelpSection[], filter: string): HelpSection[] {
  const want = filter.trim().toLowerCase();
  if (want === "") return [...sections];
  const has = (...texts: string[]) => texts.some((t) => t.toLowerCase().includes(want));
  const out: HelpSection[] = [];
  for (const s of sections) {
    if (has(s.title)) {
      out.push(s);
      continue;
    }
    const keys = s.keys.filter((e) => has(e.keys, e.help));
    const commands = s.commands.filter((c) => has(`:${c.name}`, c.args, c.help));
    if (keys.length > 0 || commands.length > 0) out.push({ ...s, keys, commands });
  }
  return out;
}
