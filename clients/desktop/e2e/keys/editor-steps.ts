// The prompt as a Vim editor (docs/keyboard.md 8), in a real browser engine: its modes in
// the bottom line, the block cursor, motions, an operator, undo, a Visual selection, the
// repeat, the app's command line from its NORMAL mode, and Enter there sending exactly the
// edited text. The walk is in a session with a conversation (the long conversation's).

import { Keys } from "../webdriver.ts";
import { check, testId, type Walk } from "./walk.ts";

/** The block cursor Vim draws in NORMAL and Visual mode, as laid out, or null. */
const BLOCK_CURSOR = `
  const c = document.querySelector("[data-keys-prompt]")?.closest(".cm-editor")
    ?.querySelector(".cm-fat-cursor");
  if (!c) return null;
  const r = c.getBoundingClientRect();
  const s = getComputedStyle(c);
  return { width: r.width, height: r.height, position: s.position, background: s.backgroundColor };`;

interface Block {
  width: number;
  height: number;
  position: string;
  background: string;
}

export async function promptEditorSteps(w: Walk): Promise<void> {
  const { shot, press, js, mode, until, shows, done, session, inPrompt, promptText } = w;
  const text = async (want: string, what: string) => {
    await until(`${what}: "${want}"`, async () => (await promptText()) === want);
  };
  const block = () => js<Block | null>(BLOCK_CURSOR);

  await press("i");
  await until("i is the prompt, in INSERT", async () => {
    return (await mode()) === "INSERT" && (await inPrompt());
  });
  await press("fix the old bug");
  await text("fix the old bug", "typed in INSERT");
  check((await block()) === null, "no block cursor while typing");
  await shot("prompt-insert");

  await press(Keys.escape);
  await until("Esc is the prompt's NORMAL mode", async () => {
    return (await mode()) === "NORMAL" && (await inPrompt());
  });
  await until("Vim draws its block cursor", async () => {
    const b = await block();
    return b !== null && b.width > 2 && b.height > 8 && b.position === "absolute";
  });
  const light = await block();
  check(
    light?.background !== "rgba(0, 0, 0, 0)",
    `the block cursor is filled (${light?.background})`,
  );
  await shot("prompt-normal");

  // A motion and an operator; undo; the same again from where undo left the cursor.
  await press("bbdw");
  await text("fix the bug", "bbdw deletes a word");
  await press("u");
  await text("fix the old bug", "u undoes it");
  await press("dw");
  await text("fix the bug", "dw again");
  // A Visual selection, drawn, and an operator on it.
  await press("0ve");
  await until("v is Visual mode", async () => (await mode()) === "VISUAL");
  check(
    await js<boolean>(`return document.querySelector(".cm-selectionBackground") !== null;`),
    "the selection is drawn",
  );
  await shot("prompt-visual");
  await press("U");
  await text("FIX the bug", "U upper-cases the selection");
  await until("back to NORMAL", async () => (await mode()) === "NORMAL");
  // The repeat.
  await press("$x.");
  await text("FIX the b", "x and . delete two letters");
  done("the prompt is a Vim editor: Esc, its block cursor, bbdw, u, Visual U, x and .");

  // `:` is the app's command line; the focus comes back to the prompt, still in NORMAL.
  await press(":");
  await session.waitFor(testId("command-line"), "the app's command line");
  await press(Keys.escape);
  await until("back in the prompt, in its NORMAL mode", async () => {
    return (await inPrompt()) && (await mode()) === "NORMAL";
  });
  await press(":");
  await press(`theme dark${Keys.enter}`);
  await until(":theme dark from the prompt", async () => {
    return (await js<string>("return document.documentElement.dataset.theme;")) === "dark";
  });
  await until("and back in the prompt's NORMAL mode", async () => {
    return (await inPrompt()) && (await mode()) === "NORMAL";
  });
  const dark = await block();
  check(
    dark !== null && dark.background !== light?.background,
    `the block cursor takes the dark theme's colour (${dark?.background})`,
  );
  await shot("prompt-normal-dark");
  await press(":");
  await press(`theme light${Keys.enter}`);
  await until(":theme light", async () => {
    return (await js<string>("return document.documentElement.dataset.theme;")) === "light";
  });
  check(await inPrompt(), "the prompt keeps the focus");
  await text("FIX the b", "the text is as it was");

  // Enter in NORMAL sends exactly what is there.
  await press(Keys.enter);
  await session.waitFor(shows("You said: FIX the b"), "the reply to the edited prompt", 30_000);
  await text("", "the prompt is empty after sending");
  // The sent text is one undo away.
  await press("u");
  await text("FIX the b", "u after sending brings the text back");
  // `/` searches the prompt's text in Vim's own line; Enter jumps, and the mode is kept.
  await press("0/the");
  await until("/ opens Vim's search line under the text", async () => {
    return js<boolean>(
      `return document.activeElement?.closest(".cm-panels") != null
         && document.activeElement?.tagName === "INPUT";`,
    );
  });
  await shot("prompt-search");
  await press(Keys.enter);
  await until("Enter is back in the prompt, in NORMAL", async () => {
    return (await inPrompt()) && (await mode()) === "NORMAL";
  });
  await press("D");
  await text("FIX ", "the search moved the cursor to its match: D deletes from there");
  // Ctrl-c in INSERT with nothing selected leaves INSERT, as in Vim; in NORMAL it is the
  // app's stop (no turn runs here: it says so or does nothing, and the prompt keeps the caret).
  await press("A");
  await until("A is INSERT", async () => (await mode()) === "INSERT");
  await press("c", [Keys.control]);
  await until("Ctrl-c in INSERT is the prompt's NORMAL mode", async () => {
    return (await mode()) === "NORMAL" && (await inPrompt());
  });
  await press("dd");
  await text("", "dd empties the prompt");
  await press(Keys.escape);
  await until("Esc in the prompt's NORMAL leaves it", async () => {
    return (await mode()) === "NORMAL" && !(await inPrompt());
  });
  done(": from the prompt's NORMAL and back; Enter sends; u, / and Ctrl-c; Esc leaves");
}
