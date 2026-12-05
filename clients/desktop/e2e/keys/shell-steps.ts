// The shell's keys: the Agents page, adding projects, the project's page, a new session,
// the sidebar, moving between sessions, the switcher, folding, settings.

import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { Keys } from "../webdriver.ts";
import { check, sleep, type Walk } from "./walk.ts";

/** Leaves two sessions in the project alpha: `w.state.first` (one turn) and `w.state.second` (empty). */
export async function shellSteps(w: Walk): Promise<void> {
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
    done,
    session,
    sb,
    home,
    inPrompt,
    promptText,
    leavePrompt,
    toNormal,
    toSidebar,
    command,
  } = w;
  // The walk's server checks no agent at start: the mock agent is checked from its row.
  await press(`:settings agents${Keys.enter}`);
  await until(":settings agents", async () => (await hash()) === "#/settings/agents");
  // The keys act on the page; h is the list of pages, on this page's entry, and l is back.
  await press("j");
  await until("the first j is in the page", async () => {
    return (await cursor()).pane === "settings-page";
  });
  await press("h");
  await until("h is the list of pages, on the shown page", async () => {
    const at = await cursor();
    return at.pane === "settings-pages" && at.row === "agents";
  });
  await press("l");
  await until("l goes into the page", async () => (await cursor()).pane === "settings-page");
  for (let i = 0; i < 12 && (await cursor()).row !== "agent:mock"; i++) await press("j");
  check((await cursor()).row === "agent:mock", "j reaches the mock agent's row");
  await press(Keys.enter);
  await session.waitFor(
    "//li[@aria-label='Mock']//*[@data-availability='available']",
    "the mock agent checked",
    30_000,
  );
  await shot("agents-by-keys");
  done("the Agents page: j moves from agent to agent, Enter checks one again");

  for (const name of ["alpha", "beta"]) {
    mkdirSync(join(home, name));
    execFileSync("git", ["init", "-q"], { cwd: join(home, name), env: sb.env });
    await addProject(join(home, name), name);
  }
  done("two projects added through hint mode and the directory field");

  await toNormal();
  await toSidebar();
  await press("gg");
  await until("gg is the first project", async () => (await cursor()).text.includes("alpha"));
  await press("l");
  await until("l on a project opens its page", async () => (await hash()).startsWith("#/p/"));
  await session.waitFor(
    "//*[@data-start-picker='model']//select",
    "the mock agent's models",
    30_000,
  );
  // The page is for typing a prompt: it opens with the caret in its box. Esc is the box's
  // own NORMAL mode and Esc again leaves the box; i goes back to it, in INSERT.
  await until("the project's page opens in its prompt", async () => (await mode()) === "INSERT");
  await leavePrompt();
  await press("i");
  await until("i goes to the prompt: INSERT", async () => (await mode()) === "INSERT");
  check(await inPrompt(), "i is the prompt");
  check((await promptText()) === "", "the i is not typed into the prompt");
  await press(`first session by keys${Keys.enter}`);
  await until("Enter starts the session", async () => (await hash()).startsWith("#/s/"));
  const first = await hash();
  w.state.first = first;
  await session.waitFor(
    "//*[@data-testid='sidebar']//a[@data-session-id][contains(., 'first session by keys')]",
    "the session, named by its prompt",
  );
  await shot("session-by-keys");
  done("the project's page: Esc and i leave and enter the prompt, Enter starts a session");

  await toNormal();
  await press("gn");
  await session.waitFor("//*[@role='dialog'][@aria-modal='true']", "the new-session dialog");
  await hintTo(button("Start session", "document.querySelector('[role=dialog]')"), "Start session");
  await until("gn starts a second session", async () => {
    const now = await hash();
    return now.startsWith("#/s/") && now !== first;
  });
  const second = await hash();
  w.state.second = second;
  done("gn opens the new-session dialog; its button is reached with a hint");

  await toNormal();
  await toSidebar();
  await press("gg");
  const seen: string[] = [];
  for (let i = 0; i < 8; i++) {
    seen.push((await cursor()).text);
    await press("j");
  }
  check(seen[0]?.includes("alpha"), `the first row is the first project (${seen[0]})`);
  check(
    seen.some((t) => t.includes("beta")),
    `j reaches the second project (${seen.join(" | ")})`,
  );
  const at = seen.findIndex((t) => t.includes("first session by keys"));
  check(at > 0, `and the sessions between them (${seen.join(" | ")})`);
  await press("gg");
  await press(`${at}j`);
  await until("a count moves that many rows", async () => {
    return (await cursor()).text.includes("first session by keys");
  });
  await press("l");
  await until("l opens the session under the cursor", async () => (await hash()) === first);
  done("the sidebar: gg, j, a count, l opens the session");

  // The sidebar lists the newer session first; ]s and [s follow its order and stop at its ends.
  const order = await js<(string | null)[]>(
    `return [...document.querySelectorAll("[data-testid=sidebar] a[data-session-id]")]
       .map((a) => a.getAttribute("href"));`,
  );
  check(order.length === 2 && order.includes(first) && order.includes(second), "two sessions");
  const [there, back] = order[0] === first ? ["]s", "[s"] : ["[s", "]s"];
  await until("the session opened in NORMAL mode, in its conversation", async () => {
    return (await mode()) === "NORMAL" && (await cursor()).pane === "conversation";
  });
  await press(there);
  await until(`${there} is the other session`, async () => (await hash()) === second);
  // It has nothing in it yet, so it opens with the caret in its prompt.
  await until("an empty session opens in its prompt", async () => (await mode()) === "INSERT");
  await leavePrompt();
  await press(back);
  await until(`${back} goes back`, async () => (await hash()) === first);
  await until("NORMAL again", async () => (await mode()) === "NORMAL");
  // Ctrl-6 without Shift, as most people type Ctrl-^ in Vim.
  await press("6", [Keys.control]);
  await until("Ctrl-^ is the session before", async () => (await hash()) === second);
  await until("in its prompt", async () => (await mode()) === "INSERT");
  await leavePrompt();
  await press("gs");
  await session.waitFor("//*[@role='dialog']//input", "the session switcher");
  await press("first");
  await sleep(300);
  await shot("switcher");
  await press(Keys.enter);
  await until("the switcher opens what matches", async () => (await hash()) === first);
  done("]s, [s and Ctrl-^ move between sessions; gs is the switcher");

  await toNormal();
  await toSidebar();
  await press("gg");
  const links = "section[aria-label=alpha] a[data-session-id]";
  check((await count(links)) > 0, "alpha shows its sessions");
  await press("zc");
  await until("zc folds the project", async () => (await count(links)) === 0);
  check((await cursor()).text.includes("alpha"), "the cursor stays on its heading");
  await press("zo");
  await until("zo unfolds it", async () => (await count(links)) > 0);
  done("zc and zo fold and unfold the project under the cursor");

  await press("G");
  await until("G is the last row", async () => (await cursor()).text.includes("Settings"));
  await press("l");
  await until("l opens Settings", async () => (await hash()).startsWith("#/settings"));
  // Settings opened with the keys on its page; h is the list of pages, on the shown one.
  await press("h");
  await until("h is the list of pages", async () => {
    return (await cursor()).pane === "settings-pages";
  });
  const shown = (await hash()).split("/")[2] ?? "servers";
  check((await cursor()).row === shown, "the cursor starts on the shown page's entry");
  await press("gg");
  await press("j");
  const page = (await cursor()).row;
  await press("l");
  await until("l opens the page under the cursor", async () => {
    return (await hash()) === `#/settings/${page}`;
  });
  await until("and moves into it", async () => (await cursor()).pane === "settings-page");
  await shot("settings-by-keys");
  await press("h");
  await until("h goes back to the list", async () => (await cursor()).pane === "settings-pages");
  done("settings: the pages are a pane, l opens a page and moves into it, h goes back");

  // The sidebar's side: on the right, where `l` reaches it; `:sidebar left` moves it to the
  // left of the main area, where `h` does; `:sidebar right` puts it back.
  const edges = () =>
    js<{ sidebar: number; main: number }>(
      `return {
         sidebar: document.querySelector("[data-testid=sidebar]").getBoundingClientRect().left,
         main: document.querySelector("main").getBoundingClientRect().left,
       };`,
    );
  const start = await edges();
  check(start.sidebar > start.main, `the sidebar is right of the main area (${start.sidebar})`);
  await command("sidebar left");
  await until(":sidebar left moves it to the left", async () => {
    const now = await edges();
    return now.sidebar < now.main;
  });
  await shot("sidebar-left");
  check((await cursor()).pane === "settings-pages", "the cursor stays where it was");
  await press("h");
  await until("h is the sidebar when it is on the left", async () => {
    return (await cursor()).pane === "sidebar";
  });
  await command("sidebar right");
  await until(":sidebar right puts it back", async () => {
    const now = await edges();
    return now.sidebar > now.main;
  });
  await press("h");
  await until("h from the sidebar on the right is the main area", async () => {
    const pane = (await cursor()).pane;
    return pane !== null && pane !== "sidebar";
  });
  await toSidebar();
  await press("h");
  done("the sidebar's side: l reaches it on the right, :sidebar left moves it and h reaches it");
}
