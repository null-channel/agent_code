// The prompt editor in the desktop app's own window, under its content security policy
// (`style-src 'self'`, clients/desktop/src-tauri/tauri.conf.json): CodeMirror writes its
// base styles into a `<style>` element, which the policy blocks; the web UI copies them into
// a constructed style sheet (clients/web/src/common/editor/styles.ts). This proves, from the
// computed styles, that the editor is styled and Vim's block cursor is drawn, in the light
// and the dark theme. The session is empty, so the caret is in its prompt.

import type { Walk } from "./host-steps.ts";
import { check, makeWalk } from "./keys/walk.ts";
import { SESSION_PROMPT } from "./prompt.ts";
import { Keys } from "./webdriver.ts";

interface Styles {
  /** CodeMirror wrote its rules into a `<style>` element. */
  tag: boolean;
  /** The `<style>` element CodeMirror wrote is ignored by the browser (the policy). */
  blocked: boolean;
  /** Constructed style sheets on the document. */
  adopted: number;
  /** From CodeMirror's base theme. */
  editorDisplay: string;
  scrollerDisplay: string;
  /** From the web UI's editor.css. */
  maxHeight: string;
  outlineStyle: string;
}

const STYLES = `
  const editor = document.querySelector("[data-keys-prompt]").closest(".cm-editor");
  const tag = [...document.head.querySelectorAll("style")]
    .find((t) => t.textContent.includes(".cm-"));
  let rules = 0;
  try { rules = tag?.sheet?.cssRules.length ?? 0; } catch {}
  const s = getComputedStyle(editor);
  return {
    tag: tag !== undefined,
    blocked: tag !== undefined && rules === 0,
    adopted: document.adoptedStyleSheets.length,
    editorDisplay: s.display,
    scrollerDisplay: getComputedStyle(editor.querySelector(".cm-scroller")).display,
    maxHeight: s.maxHeight,
    outlineStyle: s.outlineStyle,
  };`;

const BLOCK_CURSOR = `
  const c = document.querySelector(".cm-fat-cursor");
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

export async function promptEditorInTheApp(walk: Walk, out: string): Promise<void> {
  const s = walk.s();
  const { press, js, until, mode, inPrompt, promptText } = makeWalk(s, walk.sb(), out);
  await s.waitFor(SESSION_PROMPT, "the prompt editor");
  await until("the empty session opens in its prompt, in INSERT", async () => {
    return (await inPrompt()) && (await mode()) === "INSERT";
  });
  const theme = () => js<string | undefined>("return document.documentElement.dataset.theme;");
  const initial = await theme();
  const styles = await js<Styles>(STYLES);
  console.log(`    editor styles: ${JSON.stringify(styles)}`);
  check(
    styles.editorDisplay === "flex",
    "CodeMirror's base styles hold (.cm-editor is a flex box)",
  );
  check(styles.scrollerDisplay === "flex", "and its scroller too");
  check(styles.maxHeight === "320px", "the web UI's editor.css holds");
  check(
    !styles.blocked || styles.adopted > 0,
    "a blocked style element is made up for by a constructed style sheet",
  );
  await press("styled under the policy");
  await until("typed", async () => (await promptText()) === "styled under the policy");
  await walk.shot("prompt-insert-light");
  await press(Keys.escape);
  await until("the prompt's NORMAL mode", async () => (await mode()) === "NORMAL");
  const block = () => js<Block | null>(BLOCK_CURSOR);
  await until("Vim's block cursor is drawn", async () => {
    const b = await block();
    return b !== null && b.width > 2 && b.height > 8 && b.position === "absolute";
  });
  const light = await block();
  check(light?.background !== "rgba(0, 0, 0, 0)", `filled (${light?.background})`);
  await walk.shot("prompt-normal-light");
  await press(":");
  await press(`theme dark${Keys.enter}`);
  await until("the dark theme, back in the prompt's NORMAL mode", async () => {
    return (await theme()) === "dark" && (await inPrompt()) && (await mode()) === "NORMAL";
  });
  const dark = await block();
  check(
    dark !== null && dark.background !== light?.background,
    `the block cursor in the dark theme's colour (${dark?.background})`,
  );
  await walk.shot("prompt-normal-dark");
  await press("A");
  await until("A is INSERT at the end", async () => (await mode()) === "INSERT");
  await walk.shot("prompt-insert-dark");
  // Back as it was: the theme the app follows, an empty prompt, the app's NORMAL mode.
  await press(Keys.escape);
  await press(":");
  await press(`theme system${Keys.enter}`);
  await until("the system theme again, in the prompt", async () => {
    return (await theme()) === initial && (await inPrompt());
  });
  // The keys a browser keeps for itself: Ctrl-q is blockwise Visual, Ctrl-w k leaves.
  await press("q", [Keys.control]);
  await until("Ctrl-q is blockwise Visual mode", async () => (await mode()) === "V-BLOCK");
  await press(Keys.escape);
  await until("Esc is NORMAL again, in the prompt", async () => {
    return (await mode()) === "NORMAL" && (await inPrompt());
  });
  await press("dd");
  await until("dd empties the prompt", async () => (await promptText()) === "");
  await press("w", [Keys.control]);
  await press("k");
  await until("Ctrl-w k leaves the prompt", async () => !(await inPrompt()));
}
