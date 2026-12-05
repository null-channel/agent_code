// What the key-only walk's steps share: the browser session, pressing keys as a person does
// (to whatever has the focus), reading where the cursor is, and reaching a control through
// hint mode.

import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { FOCUS_IN_PROMPT, PROMPT_TEXT } from "../prompt.ts";
import type { Sandbox } from "../sandbox.ts";
import { Keys, type Session, xpathLiteral } from "../webdriver.ts";

export const TAB = "\ue004";
export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
export const text = (t: string, tag = "*") => `//${tag}[normalize-space()=${xpathLiteral(t)}]`;
export const testId = (id: string) => `//*[@data-testid=${xpathLiteral(id)}]`;

export function check(ok: unknown, what: string): void {
  if (!ok) throw new Error(`not so: ${what}`);
}

/** What the steps leave for later steps. */
export interface WalkState {
  /** The routes (`#/s/<id>`) of the two sessions the shell's steps start. */
  first: string;
  second: string;
}

export type Walk = ReturnType<typeof makeWalk>;

export function makeWalk(session: Session, sb: Sandbox, out: string) {
  const raw = session as unknown as {
    call(method: string, path: string, body?: unknown): Promise<unknown>;
  };
  let step = 0;
  const done = (what: string) => console.log(`${String(++step).padStart(2)}. ${what}`);
  const state: WalkState = { first: "", second: "" };
  const home = sb.env.HOME ?? "";
  const shot = async (name: string) => {
    await sleep(400);
    const file = join(out, `${name}.png`);
    execFileSync("import", ["-window", "root", file], { env: sb.env });
    console.log(`    screenshot ${file}`);
  };
  /** Presses keys as a person does: to whatever has the focus. `mods` are held meanwhile. */
  const press = async (keys: string, mods: readonly string[] = []) => {
    const actions: object[] = mods.map((value) => ({ type: "keyDown", value }));
    for (const value of keys) {
      actions.push({ type: "keyDown", value }, { type: "keyUp", value });
    }
    for (const value of [...mods].reverse()) actions.push({ type: "keyUp", value });
    await raw.call("POST", "/actions", { actions: [{ type: "key", id: "keyboard", actions }] });
    await sleep(150);
  };
  const js = <T>(body: string) => session.run<T>(body);
  const hash = () => js<string>("return window.location.hash;");
  const mode = () =>
    js<string | null>(
      `return document.querySelector("[data-testid=key-mode]")?.textContent ?? null;`,
    );
  const until = async (what: string, test: () => Promise<boolean>) => {
    for (let i = 0; i < 50; i++) {
      if (await test()) return;
      await sleep(100);
    }
    throw new Error(`not so after 5 s: ${what}`);
  };

  /** Where the cursor is: the pane and row holding the focus. */
  const cursor = () =>
    js<{ pane: string | null; row: string | null; text: string }>(
      `const a = document.activeElement;
       const row = a?.closest?.("[data-keys-row]") ?? null;
       const pane = a?.closest?.("[data-keys-pane]") ?? null;
       return { pane: pane?.getAttribute("data-keys-pane") ?? null,
                row: row?.getAttribute("data-keys-row") ?? null,
                text: (row?.textContent ?? "").trim().slice(0, 80) };`,
    );
  /** Activates, through hint mode, the control the JS expression `find` evaluates to. */
  const hintTo = async (find: string, what: string) => {
    await press("f");
    await session.waitFor(testId("hint-layer"), "the hint labels");
    const found = await js<string | null>(
      `const target = ${find};
       if (!target) return null;
       const at = target.getBoundingClientRect();
       let best = null;
       for (const el of document.querySelectorAll("[data-hint-label]")) {
         const r = el.getBoundingClientRect();
         const d = Math.hypot(r.left - at.left, r.top - at.top);
         if (best === null || d < best.d) best = { d, label: el.getAttribute("data-hint-label") };
       }
       return best === null ? null : best.label;`,
    );
    if (found === null) throw new Error(`nothing to hint: ${what}`);
    await press(found);
  };
  const button = (name: string, within = "document") =>
    `[...${within}.querySelectorAll("button")].find((e) => e.textContent.trim() === ${JSON.stringify(name)})`;
  const count = (selector: string) =>
    js<number>(`return document.querySelectorAll(${JSON.stringify(selector)}).length;`);

  /** Adds the directory `dir` as a project, through hint mode and the directory field. */
  const addProject = async (dir: string, name: string) => {
    await hintTo(button("Add project"), "Add project");
    await session.waitFor("//*[@role='dialog']//input[@role='combobox']", "the directory field");
    await until("the caret is in the field: INSERT", async () => (await mode()) === "INSERT");
    await press(dir);
    for (let i = 0; i < 3; i++) {
      await press(Keys.enter);
      await sleep(700);
      if ((await session.find(`//section[@aria-label='${name}']`)) !== null) break;
    }
    await session.waitFor(`//section[@aria-label='${name}']`, `the project ${name}`);
    await until("the dialog closed", async () => (await count("[role=dialog]")) === 0);
  };
  /** Types a `:` command and runs it. */
  const command = async (line: string) => {
    await press(":");
    await session.waitFor(testId("command-line"), "the command line");
    await press(line + Keys.enter);
  };
  const shows = (words: string) => `//*[text()[contains(., ${xpathLiteral(words)})]]`;
  /** Whether the focus is in a prompt box (the prompt editor). */
  const inPrompt = () => js<boolean>(`return ${FOCUS_IN_PROMPT};`);
  /** The text in the prompt box that has the focus, or null. */
  const promptText = () =>
    js<string | null>(
      `return (${PROMPT_TEXT})(document.activeElement?.closest("[data-keys-prompt]"));`,
    );
  /**
   * Out of the prompt editor from its INSERT: the first Esc is its own NORMAL mode (the bottom
   * line says NORMAL, the caret stays), the second leaves it for the app's NORMAL mode.
   */
  const leavePrompt = async () => {
    await press(Keys.escape);
    await until("Esc is the prompt's own NORMAL mode", async () => {
      return (await mode()) === "NORMAL" && (await inPrompt());
    });
    await press(Keys.escape);
    await until("Esc again leaves the prompt", async () => {
      return (await mode()) === "NORMAL" && !(await inPrompt());
    });
  };
  /**
   * Into the sidebar from the main area: the key towards the side it is on (`l` on the
   * right, `h` on the left), past the main area's own panes when they lie that way.
   */
  const toSidebar = async () => {
    const key =
      (await js<string>(
        `return document.querySelector("[data-testid=sidebar]")?.dataset.side ?? "right";`,
      )) === "left"
        ? "h"
        : "l";
    for (let i = 0; i < 4 && (await cursor()).pane !== "sidebar"; i++) await press(key);
    await until(`${key} moves to the sidebar`, async () => (await cursor()).pane === "sidebar");
  };
  /** Esc, and again while the focus is in a prompt: to the app's NORMAL mode. */
  const toNormal = async () => {
    await press(Keys.escape);
    for (let i = 0; i < 3 && (await inPrompt()); i++) await press(Keys.escape);
  };
  return {
    inPrompt,
    promptText,
    leavePrompt,
    toNormal,
    toSidebar,
    session,
    sb,
    home,
    state,
    steps: () => step,
    done,
    shot,
    press,
    js,
    hash,
    mode,
    until,
    cursor,
    hintTo,
    button,
    count,
    addProject,
    command,
    shows,
  };
}
