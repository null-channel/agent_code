// Key notation, as in Vim: a key sequence is written as its keys one after another, with
// special keys in angle brackets: `j`, `gg`, `G`, `]s`, `<C-d>`, `<C-w>h`, `<CR>`, `<Esc>`.
// A token is one key: a printable character as typed (`G`, `?`, `:`), or a bracketed name.

/** One key press, as the parser sees it: `j`, `G`, `<C-d>`, `<CR>`. */
export type KeyToken = string;

const NAMED: Readonly<Record<string, string>> = {
  Escape: "<Esc>",
  Enter: "<CR>",
  Backspace: "<BS>",
  Delete: "<Del>",
  Tab: "<Tab>",
  " ": "<Space>",
  ArrowUp: "<Up>",
  ArrowDown: "<Down>",
  ArrowLeft: "<Left>",
  ArrowRight: "<Right>",
  Home: "<Home>",
  End: "<End>",
  PageUp: "<PageUp>",
  PageDown: "<PageDown>",
};

const IGNORED = new Set([
  "Shift",
  "Control",
  "Alt",
  "AltGraph",
  "Meta",
  "OS",
  "Super",
  "Hyper",
  "CapsLock",
  "NumLock",
  "ScrollLock",
  "Fn",
  "FnLock",
  "Dead",
  "Unidentified",
  "Process",
  "Compose",
]);

/** The parts of a keyboard event the notation needs (a `KeyboardEvent` has them). */
export interface KeyPress {
  readonly key: string;
  readonly ctrlKey: boolean;
  readonly shiftKey: boolean;
  readonly altKey: boolean;
  readonly metaKey: boolean;
}

/**
 * The token for a key press, or null for a key that is no command on its own (a modifier,
 * a dead key, an input method's key) or is held with Alt or Super/Command, which stay the
 * system's. `Ctrl-[` is `<Esc>`, as everywhere in Vim.
 */
export function tokenOf(e: KeyPress): KeyToken | null {
  if (e.altKey || e.metaKey) return null;
  const key = e.key;
  if (key === undefined || key === "" || IGNORED.has(key)) return null;
  if (e.ctrlKey) {
    if (key === "[") return "<Esc>";
    // Ctrl-6 is Ctrl-^, with Shift or without, as in Vim.
    if (key === "^" || key === "6") return "<C-^>";
    const named = NAMED[key];
    if (named !== undefined) return `<C-${named.slice(1, -1)}>`;
    if (key.length !== 1) return `<C-${key}>`;
    const lower = key.toLowerCase();
    return e.shiftKey && lower !== key.toUpperCase() ? `<C-S-${lower}>` : `<C-${lower}>`;
  }
  const named = NAMED[key];
  if (named !== undefined) return named;
  if (key.length === 1) return key;
  // F1, Insert, media keys and the like.
  return `<${key}>`;
}

/**
 * Splits written keys into tokens: `<C-w>h` -> [`<C-w>`, `h`]. A `<` that does not open a
 * bracketed name is the key `<` itself. Modifier prefixes are normalised (`<c-w>` -> `<C-w>`).
 */
export function parseKeys(keys: string): KeyToken[] {
  const out: KeyToken[] = [];
  let i = 0;
  while (i < keys.length) {
    const ch = keys[i] as string;
    if (ch === "<") {
      const end = keys.indexOf(">", i + 2);
      const inner = end > 0 ? keys.slice(i + 1, end) : "";
      if (end > 0 && /^[A-Za-z0-9^-]+$/.test(inner) && !inner.includes("<")) {
        out.push(normaliseName(inner));
        i = end + 1;
        continue;
      }
    }
    out.push(ch);
    i += 1;
  }
  return out;
}

function normaliseName(inner: string): KeyToken {
  const m = /^([cCsS]-)+/.exec(inner);
  if (m === null) return `<${canonical(inner)}>`;
  const mods = m[0].toUpperCase();
  const rest = inner.slice(m[0].length);
  const name = rest.length === 1 ? (mods.includes("S-") ? rest.toLowerCase() : rest) : rest;
  return `<${mods}${rest.length === 1 ? name : canonical(name)}>`;
}

const CANONICAL: Readonly<Record<string, string>> = {
  esc: "Esc",
  escape: "Esc",
  cr: "CR",
  enter: "CR",
  return: "CR",
  bs: "BS",
  del: "Del",
  tab: "Tab",
  space: "Space",
  up: "Up",
  down: "Down",
  left: "Left",
  right: "Right",
  home: "Home",
  end: "End",
  pageup: "PageUp",
  pagedown: "PageDown",
};

function canonical(name: string): string {
  return CANONICAL[name.toLowerCase()] ?? name;
}

const SHOWN: Readonly<Record<string, string>> = {
  "<Esc>": "Esc",
  "<CR>": "Enter",
  "<BS>": "Backspace",
  "<Del>": "Delete",
  "<Tab>": "Tab",
  "<Space>": "Space",
  "<Up>": "Up",
  "<Down>": "Down",
  "<Left>": "Left",
  "<Right>": "Right",
};

/** How a token is shown to a person: `<C-w>` -> `Ctrl-w`, `<CR>` -> `Enter`, `g` -> `g`. */
export function showToken(token: KeyToken): string {
  const shown = SHOWN[token];
  if (shown !== undefined) return shown;
  if (token.length > 2 && token.startsWith("<") && token.endsWith(">")) {
    return token
      .slice(1, -1)
      .replace(/^C-S-/, "Ctrl-Shift-")
      .replace(/^C-/, "Ctrl-")
      .replace(/^S-/, "Shift-");
  }
  return token;
}

/**
 * How written keys are shown: plain characters run together (`gg`, `]s`, `zz`) and a
 * special key stands apart (`Ctrl-w h`, `Ctrl-d`).
 */
export function showKeys(keys: string | readonly KeyToken[]): string {
  const tokens = typeof keys === "string" ? parseKeys(keys) : keys;
  let out = "";
  let lastSpecial = false;
  tokens.forEach((t, i) => {
    const special = t.length > 1;
    if (i > 0 && (special || lastSpecial)) out += " ";
    out += showToken(t);
    lastSpecial = special;
  });
  return out;
}
