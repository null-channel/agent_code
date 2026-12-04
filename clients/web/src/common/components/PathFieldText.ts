// The text side of the directory field: what a typed path asks `project/browse` for, which
// suggestions still fit it, what Tab completes it to, and what taking a suggestion makes of it.
// Pure functions, so the rules are tested on their own.

import type { DirectoryEntry } from "@agentcode/protocol";

/**
 * What the field's text stands for: an empty field (or leading blanks only) means `~/`,
 * and `~` alone means `~/`, as the server reads them.
 */
export function effectivePath(value: string): string {
  const text = value.trimStart();
  if (text === "" || text === "~") return "~/";
  return text;
}

/** The directory part (up to and including the last `/`) and the beginning of a name. */
export function splitPath(value: string): { readonly dir: string; readonly name: string } {
  const path = effectivePath(value);
  const at = path.lastIndexOf("/");
  return { dir: path.slice(0, at + 1), name: path.slice(at + 1) };
}

/**
 * Whether `entryName` fits the typed beginning `name`, by the server's rules: ignoring case
 * unless `name` has a capital letter, and names beginning with `.` only when `name` does.
 */
export function fits(entryName: string, name: string): boolean {
  if (entryName.startsWith(".") && !name.startsWith(".")) return false;
  if (name !== name.toLowerCase()) return entryName.startsWith(name);
  return entryName.toLowerCase().startsWith(name.toLowerCase());
}

/** The entries that still fit the typed beginning `name`. */
export function fitting(entries: readonly DirectoryEntry[], name: string): DirectoryEntry[] {
  return entries.filter((e) => fits(e.name, name));
}

/**
 * The text after taking `entry`: what follows the last `/` becomes the entry's name and a
 * `/` follows it; the beginning stays as typed (`~/co` and `code` give `~/code/`).
 */
export function takeEntry(value: string, entry: Pick<DirectoryEntry, "name">): string {
  return `${splitPath(value).dir}${entry.name}/`;
}

/**
 * What Tab completes `value` to with no suggestion highlighted, or null when there is
 * nothing to complete. One suggestion is taken whole; several extend the typed name to the
 * longest beginning they all share, written as the suggestions write it (when they write it
 * differently, only as far as they agree).
 */
export function completeTab(value: string, entries: readonly DirectoryEntry[]): string | null {
  const [first] = entries;
  if (first === undefined) return null;
  if (entries.length === 1) return takeEntry(value, first);
  const { dir, name } = splitPath(value);
  let shared = first.name.length;
  for (const e of entries) {
    let i = 0;
    while (i < shared && i < e.name.length && e.name[i] === first.name[i]) i += 1;
    shared = i;
  }
  if (shared <= name.length) return null;
  return `${dir}${first.name.slice(0, shared)}`;
}

/** A root without its trailing `/`, so `/a/b/` and `/a/b` compare equal (`/` stays `/`). */
export function withoutSlash(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  return trimmed === "" && path.startsWith("/") ? "/" : trimmed;
}
