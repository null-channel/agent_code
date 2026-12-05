// A session by keys alone: trusting a project, a permission request answered, the
// conversation's cursor, the turn's changes and its diff, a revert, usage.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { makeProject } from "../project.ts";
import { editWithPause, multiLinePermission, scriptPrompt } from "../scripts.ts";
import { Keys } from "../webdriver.ts";
import { check, sleep, type Walk } from "./walk.ts";

/** Adds the walk's project (a git repository with its own configuration) and works in it. */
export async function sessionSteps(w: Walk): Promise<void> {
  const {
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
    done,
    session,
    sb,
    home,
    leavePrompt,
    toNormal,
  } = w;
  const root = makeProject(home, sb.env);
  await addProject(root, "walk-project");
  await toNormal();
  await press("h");
  await until("the sidebar", async () => (await cursor()).pane === "sidebar");
  await press("gg");
  for (let i = 0; i < 12; i++) {
    const at = await cursor();
    if (at.row?.startsWith("project:") === true && at.text.includes("walk-project")) break;
    await press("j");
  }
  check((await cursor()).text.includes("walk-project"), "j reaches the new project's heading");
  await press("l");
  await until("its page", async () => (await hash()).startsWith("#/p/"));
  await until("opens in its prompt", async () => (await mode()) === "INSERT");
  await leavePrompt();
  await command("trust");
  await session.waitFor("//*[@role='dialog']//*[contains(., 'cargo test*')]", "what it would load");
  const trust = "Trust and load this configuration";
  check(
    (await js<string>(`return document.activeElement?.textContent?.trim() ?? "";`)) !== trust,
    "the dialog does not open on the button that trusts",
  );
  await hintTo(button(trust, "document.querySelector('[role=dialog]')"), trust);
  await session.waitFor(shows("Trusted. Its configuration is loaded"), "trusted");
  await press("q");
  await until("q closes the dialog", async () => (await count("[role=dialog]")) === 0);
  done(":trust shows the project's configuration and asks; q closes the dialog");

  await press("i");
  await until("i is the prompt", async () => (await mode()) === "INSERT");
  await press(scriptPrompt(multiLinePermission) + Keys.enter);
  await until("the session starts", async () => (await hash()).startsWith("#/s/"));
  await session.waitFor("//button[normalize-space()='Allow once']", "the request", 30_000);
  await until("the bottom line says that a request waits", async () => {
    const words = await js<string | null>(
      `return document.querySelector("[data-testid=slot-waiting]")?.textContent ?? null;`,
    );
    return words === "A request is waiting";
  });
  check(
    !(await js<boolean>(`return document.activeElement.closest("[data-request-id]") !== null;`)),
    "the request did not take the focus",
  );
  await shot("request-waiting");
  await leavePrompt();
  await until("Esc leaves the prompt", async () => (await mode()) === "NORMAL");
  // An answer key acts on a request that has been on screen for half a second.
  await sleep(700);
  await press("a");
  await session.waitFor(shows("Ran it (allow)."), "the agent's reply after the answer", 30_000);
  done("a permission request: the bottom line says one waits, a allows it once");

  await press("G");
  await until("G is in the conversation", async () => (await cursor()).pane === "conversation");
  const lastRow = (await cursor()).row;
  await press("gg");
  await until("gg is its first row", async () => {
    const at = await cursor();
    return at.pane === "conversation" && at.row !== null && at.row !== lastRow;
  });
  const firstRow = (await cursor()).row;
  await press("j");
  await until("j moves down a row", async () => (await cursor()).row !== firstRow);
  await press("G");
  await until("G is its last row", async () => (await cursor()).row === lastRow);
  done("the conversation: gg, j and G move the cursor over its rows");

  const file = join(root, "src", "main.rs");
  const original = readFileSync(file, "utf8");
  await press("i");
  await until("i is the prompt", async () => (await mode()) === "INSERT");
  await press(scriptPrompt(editWithPause) + Keys.enter);
  await session.waitFor("//button[starts-with(normalize-space(), 'Apply')]", "the edit's request");
  writeFileSync(file, original.replace('"hello"', '"hello from the keys"'));
  await leavePrompt();
  await sleep(700);
  await press("a");
  await session.waitFor(shows("Edited src/main.rs."), "the turn's end", 30_000);
  await press("G");
  await until("the cursor is on the last turn", async () => {
    return (await cursor()).pane === "conversation";
  });
  await press("gd");
  await until("gd opens the Changes tab", async () => (await hash()).endsWith("/changes"));
  await until("with the cursor on the turn", async () => {
    const at = await cursor();
    return at.pane === "changes-turns" && at.row !== null && at.row !== "session";
  });
  await press("l");
  await until("l is the files", async () => (await cursor()).row === "file:src/main.rs");
  await press(Keys.enter);
  await session.waitFor(shows("hello from the keys"), "the diff");
  await press("]c");
  await until("]c is the diff's first change", async () => {
    return (await cursor()).row?.startsWith("change:src/main.rs:") === true;
  });
  await shot("changes-by-keys");
  done("gd opens the turn's changes; l, Enter and ]c reach the file, its diff and a change");

  await command("revert");
  await session.waitFor("//*[@role='dialog']//*[contains(., 'src/main.rs')]", "what would change");
  const focused = await js<string>(`return document.activeElement?.textContent?.trim() ?? "";`);
  check(!focused.startsWith("Revert files"), `the dialog does not open on Revert (${focused})`);
  await shot("revert-by-keys");
  await hintTo(
    `[...document.querySelectorAll("[role=dialog] button")]
       .find((e) => e.textContent.trim().startsWith("Revert files"))`,
    "Revert files",
  );
  await session.waitFor("//*[@role='dialog']//button[normalize-space()='Done']", "the result");
  check(readFileSync(file, "utf8") === original, "the file is restored on disk");
  await hintTo(button("Done", "document.querySelector('[role=dialog]')"), "Done");
  await until("the dialog closed", async () => (await count("[role=dialog]")) === 0);
  done(":revert shows what would change and asks; the file is restored");

  await toNormal();
  await press("gt");
  await until("gt is the next tab", async () => (await hash()).endsWith("/usage"));
  await press("G");
  await until("G is a turn's row", async () => (await cursor()).pane === "usage-totals");
  await press(Keys.enter);
  const turnsPane = '[data-keys-pane="usage-turns"]';
  await until("Enter shows the rows behind it", async () => (await count(turnsPane)) === 1);
  await shot("usage-by-keys");
  await press("-");
  await until("- closes them", async () => (await count(turnsPane)) === 0);
  await command("usage 7d by agent");
  await until(":usage opens the usage page", async () => (await hash()).startsWith("#/usage"));
  await until("grouped by agent", async () => {
    const pressed = await js<string[]>(
      `return [...document.querySelectorAll("button[aria-pressed=true]")]
         .map((b) => b.textContent.trim());`,
    );
    return pressed.some((t) => /agent/i.test(t));
  });
  done("gt reaches the Usage tab; Enter and - open and close a turn's rows; :usage 7d by agent");
}
