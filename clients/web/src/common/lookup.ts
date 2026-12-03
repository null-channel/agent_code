// Looking a value up in a table by a string that came from outside: a server, an agent, a
// project's files. A plain object also answers to the names every object inherits
// (`constructor`, `toString`, `__proto__`), with values that are not what the table holds: a
// status or an id spelled that way would put a function or an object where a word was
// expected, and drawing it can take the whole page down. `own` answers only to the table's
// own keys.

/** The table's own value for `key`, or undefined: inherited members never match. */
export function own<T>(table: Readonly<Record<string, T>>, key: string): T | undefined {
  return Object.hasOwn(table, key) ? table[key] : undefined;
}
