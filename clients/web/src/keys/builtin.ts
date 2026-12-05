// The engine's own keys and commands: those that need nothing from a view (docs/keyboard.md
// 3.1 and 3.2, `:settings`, `:theme`, `:keys`, `:help`, `:usage`). Views' keys come first,
// so a view can take any of these over where it means something else (the conversation's
// `G` follows the stream).

import type { ThemePreference, ThemeStore } from "../app/theme";
import { focusMainArea } from "../common/hooks/focus";
import { defineKeys } from "./catalog";
import { firstField, isShown, KEY_ATTRS, mainPane, topModal } from "./dom";
import type { KeyEngine } from "./engine";
import {
  activateRow,
  copyRow,
  halfScreen,
  jump,
  listPane,
  moveRows,
  placeRow,
  scrollLines,
  wholeScreen,
} from "./list";
import { cyclePane, movePane, previousPane } from "./panes";
import type { KeyContext } from "./registry";

export const ANYWHERE_KEYS = defineKeys({
  section: "Anywhere",
  keys: {
    ":": "Command line",
    f: "Hint mode: a label on everything you can click or type into",
    "?": "These keys",
    "g?": "These keys",
    h: "Pane to the left",
    l: "Pane to the right",
    "<C-w>h": { help: "Pane to the left", browser: true },
    "<C-w>l": { help: "Pane to the right", browser: true },
    "<C-w>w": { help: "Next pane", browser: true },
    "<C-w>p": { help: "The pane you were in before", browser: true },
    i: "To the prompt, or the view's first text field",
    gi: "To the prompt, or the view's first text field",
    gu: "Usage page",
    "g,": "Settings",
    "<C-o>": "Back",
    "<C-i>": "Forward",
    K: "What hovering would show for the thing under the cursor",
  },
  commands: {
    settings: { args: "[page]", help: "Settings" },
    theme: { args: "[light|dark|system]", help: "Theme" },
    keys: "The key list",
    help: "The key list",
    usage: "The usage page",
  },
});

export const MOVING_KEYS = defineKeys({
  section: "Moving in any pane",
  keys: {
    j: "Next row",
    k: "Previous row",
    gg: "First row; 12gg goes to row 12",
    G: "Last row; 12G goes to row 12",
    "<C-d>": "Half a screen down",
    "<C-u>": "Half a screen up",
    "<C-e>": "Scroll one line down; the cursor stays if it can",
    "<C-y>": "Scroll one line up; the cursor stays if it can",
    "<C-f>": { help: "A screen down", browser: true },
    "<C-b>": { help: "A screen up", browser: true },
    zz: "The cursor's row in the middle",
    zt: "The cursor's row at the top",
    zb: "The cursor's row at the bottom",
    "<CR>": "Open or act on the row",
    yy: "Copy the row's text",
  },
});

export const DIALOG_KEYS = defineKeys({
  section: "In a dialog",
  keys: { q: "Close it, as Esc does" },
});

/** What the engine's own keys need from the app. */
export interface BuiltinApp {
  readonly navigate: (path: string) => void;
  readonly theme: ThemeStore;
  /** The settings pages, for `:settings` and its completion. */
  readonly settingsPages: () => readonly { readonly id: string; readonly title: string }[];
  /** Whether a top-level page lives at `path` (`/usage`). */
  readonly hasRoute: (path: string) => boolean;
  /** In the desktop app, where a browser's own keys (`<C-f>`, `<C-w>`) are free. */
  readonly desktop: boolean;
}

/** The view's prompt, else the first text field of the dialog or the main area. */
function promptField(): HTMLElement | null {
  const modal = topModal();
  if (modal !== null) return firstField(modal);
  for (const el of document.querySelectorAll<HTMLElement>(`[${KEY_ATTRS.prompt}]`)) {
    if (isShown(el) && !el.matches(":disabled")) return el;
  }
  const main = mainPane();
  return main !== null ? firstField(main) : null;
}

/** What hovering shows for `el`: its tooltip or `title`, else those of what it holds. */
export function hoverText(el: Element | null): string | null {
  if (el === null) return null;
  const own = textsOf(el);
  if (own.length > 0) return own.join(" · ");
  const inside: string[] = [];
  for (const child of el.querySelectorAll("[title], [aria-describedby]")) {
    for (const t of textsOf(child)) if (!inside.includes(t)) inside.push(t);
    if (inside.length >= 3) break;
  }
  return inside.length > 0 ? inside.join(" · ") : null;
}

function textsOf(el: Element): string[] {
  const out: string[] = [];
  for (const id of (el.getAttribute("aria-describedby") ?? "").split(/\s+/)) {
    const tip = id === "" ? null : document.getElementById(id);
    const text = tip?.getAttribute("role") === "tooltip" ? tip.textContent?.trim() : "";
    if (text) out.push(text);
  }
  const title = el.getAttribute("title")?.trim();
  if (title && !out.includes(title)) out.push(title);
  return out;
}

const THEMES: readonly ThemePreference[] = ["light", "dark", "system"];

/** Adds the engine's own keys and commands; returns their removal. */
export function installBuiltins(engine: KeyEngine, app: BuiltinApp): () => void {
  const env = engine.env;
  const list = (ctx: KeyContext) => listPane(ctx.target, topModal());
  const withPane = (fn: (pane: HTMLElement, ctx: KeyContext) => boolean | undefined) => {
    return (ctx: KeyContext) => {
      const pane = list(ctx);
      return pane === null ? false : fn(pane, ctx);
    };
  };
  const toPrompt = (ctx: KeyContext) => {
    // A row holding a field (a settings page's control): its field.
    const field = (ctx.row !== null ? firstField(ctx.row) : null) ?? promptField();
    if (field === null) ctx.say("No text field here");
    else field.focus();
  };
  const hover = (ctx: KeyContext) => {
    const text = hoverText(ctx.target);
    ctx.say(text ?? "Nothing to show here");
  };
  const usage = () => {
    if (app.hasRoute("/usage")) app.navigate("/usage");
    else engine.say("There is no usage page", { error: true });
  };
  const help = () => engine.openHelp();
  const desktop = () => app.desktop;
  const pages = () => app.settingsPages();

  const anywhere = {
    keys: {
      ":": () => engine.openCommand(),
      f: () => engine.hint(),
      "?": help,
      "g?": help,
      h: (ctx: KeyContext) => movePane(env, ctx.target, -1),
      l: (ctx: KeyContext) => movePane(env, ctx.target, 1),
      "<C-w>h": (ctx: KeyContext) => void movePane(env, ctx.target, -1),
      "<C-w>l": (ctx: KeyContext) => void movePane(env, ctx.target, 1),
      "<C-w>w": (ctx: KeyContext) => void cyclePane(env, ctx.target),
      "<C-w>p": () => void previousPane(env, engine.cursor),
      i: toPrompt,
      gi: toPrompt,
      gu: usage,
      "g,": () => app.navigate("/settings"),
      "<C-o>": () => window.history.back(),
      "<C-i>": () => window.history.forward(),
      K: hover,
    },
    commands: {
      settings: {
        run: ({ args, say }: { args: string; say: KeyContext["say"] }) => {
          if (args === "") return app.navigate("/settings");
          const want = args.toLowerCase();
          const page =
            pages().find((p) => p.id === want || p.title.toLowerCase() === want) ??
            pages().find((p) => p.id.startsWith(want) || p.title.toLowerCase().startsWith(want));
          if (page === undefined) {
            say(`No settings page: ${args}`, { error: true });
            return;
          }
          app.navigate(`/settings/${encodeURIComponent(page.id)}`);
          // The keys act on the page asked for, also when the cursor was in the list of pages.
          focusMainArea();
        },
        complete: (argv: readonly string[]) => (argv.length === 1 ? pages().map((p) => p.id) : []),
      },
      theme: {
        run: ({ args, say }: { args: string; say: KeyContext["say"] }) => {
          if (args === "") {
            say(`Theme: ${app.theme.getSnapshot().preference}`);
            return;
          }
          const theme = THEMES.find((t) => t === args.toLowerCase());
          if (theme === undefined) say(`No such theme: ${args}`, { error: true });
          else app.theme.set(theme);
        },
        complete: (argv: readonly string[]) => (argv.length === 1 ? THEMES : []),
      },
      keys: help,
      help,
      usage,
    },
  };

  const moving = {
    keys: {
      j: withPane((p, c) => void moveRows(env, p, c.target, c.count ?? 1)),
      k: withPane((p, c) => void moveRows(env, p, c.target, -(c.count ?? 1))),
      gg: withPane((p, c) => void jump(env, p, "first", c.count)),
      G: withPane((p, c) => void jump(env, p, "last", c.count)),
      "<C-d>": withPane((p, c) => void halfScreen(env, p, c.target, true)),
      "<C-u>": withPane((p, c) => void halfScreen(env, p, c.target, false)),
      "<C-e>": withPane((p, c) => void scrollLines(env, p, c.target, c.count ?? 1)),
      "<C-y>": withPane((p, c) => void scrollLines(env, p, c.target, -(c.count ?? 1))),
      "<C-f>": { when: desktop, run: withPane((p, c) => void wholeScreen(env, p, c.target, true)) },
      "<C-b>": {
        when: desktop,
        run: withPane((p, c) => void wholeScreen(env, p, c.target, false)),
      },
      zz: withPane((p, c) => void placeRow(env, p, c.target, "center")),
      zt: withPane((p, c) => void placeRow(env, p, c.target, "top")),
      zb: withPane((p, c) => void placeRow(env, p, c.target, "bottom")),
      "<CR>": withPane((p, c) => activateRow(p, c.target)),
      yy: withPane((p, c) => copyRow(env, p, c.target)),
    },
  };

  const inDialog = {
    keys: {
      // Escape as the dialog's own handler hears it (the focus trap closes the top dialog).
      q: (ctx: KeyContext) => {
        const at = ctx.target ?? topModal();
        at?.dispatchEvent(
          new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
        );
      },
    },
  };
  // In a dialog: hints, the hover text and its first field work too.
  const anywhereInDialog = { keys: { f: anywhere.keys.f, K: hover, i: toPrompt, gi: toPrompt } };

  const off = [
    engine.registerOwn(ANYWHERE_KEYS, anywhere, "page"),
    engine.registerOwn(ANYWHERE_KEYS, anywhereInDialog, "dialog"),
    engine.registerOwn(MOVING_KEYS, moving, "both"),
    engine.registerOwn(DIALOG_KEYS, inDialog, "dialog"),
  ];
  return () => {
    for (const f of off) f();
  };
}
