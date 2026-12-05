// The Vim keys' engine in a browser against a real server: what its unit tests only see in a
// simulated page (real key events, layout, scrolling, focus). The browser is WebKit's
// MiniBrowser (the engine the desktop app uses), driven through WebKitWebDriver on a virtual
// display, in the walk's sandbox, against
// `agentcode serve --listen 127.0.0.1:<port> --web <clients/web/dist>` with the mock agent.
// After the page is connected, every step is done with keys alone.
//
//   node e2e/keys.ts               (needs clients/web/dist: pnpm --filter @agentcode/web build)
//
// Environment: AGENTCODE_BIN_DIR (the directory holding `agentcode`), AGENTCODE_E2E_OUT
// (screenshots; default e2e/output/keys), MINIBROWSER (default
// /usr/lib/webkit2gtk-4.1/MiniBrowser).

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { makeProject } from "./project.ts";
import { type Sandbox, startSandbox } from "./sandbox.ts";
import { editWithPause, multiLinePermission, scriptPrompt } from "./scripts.ts";
import { Keys, Session, xpathLiteral } from "./webdriver.ts";

const here = new URL(".", import.meta.url).pathname;
const webDist = resolve(here, "../../web/dist");
const binDir = process.env.AGENTCODE_BIN_DIR;
const out = resolve(process.env.AGENTCODE_E2E_OUT ?? join(here, "output", "keys"));
const browser = process.env.MINIBROWSER ?? "/usr/lib/webkit2gtk-4.1/MiniBrowser";

const TAB = "";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const text = (t: string, tag = "*") => `//${tag}[normalize-space()=${xpathLiteral(t)}]`;
const testId = (id: string) => `//*[@data-testid=${xpathLiteral(id)}]`;

function freePort(): Promise<number> {
  return new Promise((done, fail) => {
    const server = createServer();
    server.on("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      const port = typeof address === "object" && address !== null ? address.port : 0;
      server.close(() => done(port));
    });
  });
}

function check(ok: unknown, what: string): void {
  if (!ok) throw new Error(`not so: ${what}`);
}

async function main(): Promise<void> {
  if (!existsSync(join(webDist, "index.html"))) {
    console.error(`keys: no ${webDist}; run pnpm --filter @agentcode/web build`);
    process.exitCode = 2;
    return;
  }
  const sb: Sandbox = await startSandbox({
    pathPrepend: binDir !== undefined ? [binDir] : [],
    out,
  });
  let server: ChildProcess | null = null;
  let s: Session | null = null;
  let failed = false;
  let step = 0;
  const done = (what: string) => console.log(`${String(++step).padStart(2)}. ${what}`);
  try {
    const port = await freePort();
    server = spawn(
      "agentcode",
      ["serve", "--listen", `127.0.0.1:${port}`, "--web", webDist, "--no-probe"],
      {
        env: sb.env,
        stdio: "ignore",
      },
    );
    const url = `http://127.0.0.1:${port}/`;
    for (let i = 0; ; i++) {
      try {
        if ((await fetch(`${url}healthz`)).ok) break;
      } catch (error) {
        if (i > 100) throw error;
      }
      await sleep(100);
    }
    console.log(`keys: server ${url}, display ${sb.display}, output ${out}`);
    s = await Session.start(sb.driver, browser, ["--automation"]);
    const session = s;
    const raw = session as unknown as {
      call(method: string, path: string, body?: unknown): Promise<unknown>;
    };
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

    await session.setWindowSize(1200, 800);
    await session.go(url);
    const tokenFile = join(sb.root, "token");
    sb.exec("agentcode", [
      "token",
      "create",
      "--no-start",
      ...["--scope", "read", "--scope", "operate", "--scope", "admin"],
      ...["--save", tokenFile],
      "keys",
    ]);
    await session.click(await session.waitFor(text("Change token", "button"), "Change token"));
    const token = await session.waitFor("//*[@role='dialog']//input[@type='password']", "token");
    await session.type(token, readFileSync(tokenFile, "utf8").trim() + Keys.enter);
    await session.waitFor(text("Connected to agentcode"), "connected", 30_000);
    // From here on, keys only.

    await session.waitFor(testId("bottom-line"), "the bottom line");
    await until("NORMAL once nothing is typed into", async () => (await mode()) === "NORMAL");
    const layout = await js<{ bottom: number; height: number; inner: number; page: number }>(
      `const r = document.querySelector("[data-testid=bottom-line]").getBoundingClientRect();
       return { bottom: Math.round(r.bottom), height: Math.round(r.height),
                inner: window.innerHeight, page: document.documentElement.scrollHeight };`,
    );
    check(layout.height === 24, `the bottom line is one thin line (${layout.height}px)`);
    check(
      Math.abs(layout.bottom - layout.inner) <= 1,
      `it is at the window's bottom edge (${layout.bottom} of ${layout.inner})`,
    );
    check(layout.page <= layout.inner, `the page does not scroll (${layout.page})`);
    await shot("bottom-line");
    done("the bottom line: one line at the bottom of the window, NORMAL");

    const start = await hash();
    await press("g,");
    await until("g, opens Settings", async () => (await hash()).startsWith("#/settings"));
    await press("o", [Keys.control]);
    await until("Ctrl-o goes back", async () => (await hash()) === start);
    await press("gu");
    await until("gu opens Usage", async () => (await hash()).startsWith("#/usage"));
    done("g, and gu go to Settings and Usage, Ctrl-o goes back");

    await press(":");
    await session.waitFor(testId("command-line"), "the command line");
    await press(`sett${TAB}`);
    const completed = await js<string>(
      `return document.querySelector("[data-testid=command-line]").value;`,
    );
    check(completed.startsWith("settings"), `Tab completes the name (${completed})`);
    await press(`key${TAB}`);
    const argument = await js<string>(
      `return document.querySelector("[data-testid=command-line]").value;`,
    );
    check(/^settings keyboard\s*$/.test(argument), `and the argument (${argument})`);
    await shot("command-line");
    await press(Keys.enter);
    await until(":settings keyboard", async () => (await hash()) === "#/settings/keyboard");
    await until("the command line closed", async () => (await mode()) === "NORMAL");
    done("the command line: Tab completes a name and its argument, Enter runs it");

    const scrolled = () =>
      js<number>(
        `return [...document.querySelectorAll("*")].reduce((a, e) => a + e.scrollTop, 0);`,
      );
    const before = await scrolled();
    await press("d", [Keys.control]);
    await sleep(300);
    const after = await scrolled();
    check(after > before, `Ctrl-d scrolls the key list (${before} to ${after})`);
    await press("u", [Keys.control]);
    await sleep(300);
    check((await scrolled()) < after, "and Ctrl-u scrolls back");
    done("Ctrl-d and Ctrl-u scroll a page that has no rows");

    await press("?");
    await session.waitFor("//*[@role='dialog'][@aria-modal='true']", "the help");
    await shot("help");
    await press(Keys.escape);
    await until("Esc closes the help", async () => {
      return (await session.find("//*[@role='dialog'][@aria-modal='true']")) === null;
    });
    done("? opens the help, Esc closes it");

    await press("f");
    await session.waitFor(testId("hint-layer"), "the hint labels");
    const hints = await js<number>(`return document.querySelectorAll("[data-hint-label]").length;`);
    check(hints > 3, `hint mode labels what is on screen (${hints})`);
    check((await mode()) === "HINT", "the mode is HINT");
    await shot("hints");
    // The label drawn on the sidebar's Usage entry: the one nearest its top left corner.
    const label = await js<string>(
      `const target = [...document.querySelectorAll("a, button")]
         .find((e) => e.textContent.trim() === "Usage");
       const at = target.getBoundingClientRect();
       let best = null;
       for (const el of document.querySelectorAll("[data-hint-label]")) {
         const r = el.getBoundingClientRect();
         const d = Math.hypot(r.left - at.left, r.top - at.top);
         if (best === null || d < best.d) best = { d, label: el.getAttribute("data-hint-label") };
       }
       return best.label;`,
    );
    await press(label);
    await until(`the label ${label} opens Usage`, async () => (await hash()).startsWith("#/usage"));
    check((await session.find(testId("hint-layer"))) === null, "the labels are gone");
    await press("f");
    await session.waitFor(testId("hint-layer"), "the hint labels again");
    await press(Keys.escape);
    await until("Esc leaves hint mode", async () => (await mode()) === "NORMAL");
    done("f labels the controls, a label activates one, Esc cancels");

    // --- The shell's keys: sidebar, project page, switcher, settings ----------------------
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

    const home = sb.env.HOME ?? "";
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
    for (const name of ["alpha", "beta"]) {
      mkdirSync(join(home, name));
      execFileSync("git", ["init", "-q"], { cwd: join(home, name), env: sb.env });
      await addProject(join(home, name), name);
    }
    done("two projects added through hint mode and the directory field");

    await press(Keys.escape);
    await press("h");
    await until("h moves to the sidebar", async () => (await cursor()).pane === "sidebar");
    await press("gg");
    await until("gg is the first project", async () => (await cursor()).text.includes("alpha"));
    await press("l");
    await until("l on a project opens its page", async () => (await hash()).startsWith("#/p/"));
    await session.waitFor(
      "//*[@data-start-picker='model']//select",
      "the mock agent's models",
      30_000,
    );
    // The page is for typing a prompt: it opens with the caret in its box. Esc leaves the
    // box, i goes back to it.
    await until("the project's page opens in its prompt", async () => (await mode()) === "INSERT");
    await press(Keys.escape);
    await until("Esc leaves the prompt: NORMAL", async () => (await mode()) === "NORMAL");
    await press("i");
    await until("i goes to the prompt: INSERT", async () => (await mode()) === "INSERT");
    check(
      (await js<string>("return document.activeElement.value ?? '?';")) === "",
      "the i is not typed into the prompt",
    );
    await press(`first session by keys${Keys.enter}`);
    await until("Enter starts the session", async () => (await hash()).startsWith("#/s/"));
    const first = await hash();
    await session.waitFor(
      "//*[@data-testid='sidebar']//a[@data-session-id][contains(., 'first session by keys')]",
      "the session, named by its prompt",
    );
    await shot("session-by-keys");
    done("the project's page: Esc and i leave and enter the prompt, Enter starts a session");

    await press(Keys.escape);
    await press("gn");
    await session.waitFor("//*[@role='dialog'][@aria-modal='true']", "the new-session dialog");
    await hintTo(
      button("Start session", "document.querySelector('[role=dialog]')"),
      "Start session",
    );
    await until("gn starts a second session", async () => {
      const now = await hash();
      return now.startsWith("#/s/") && now !== first;
    });
    const second = await hash();
    done("gn opens the new-session dialog; its button is reached with a hint");

    await press(Keys.escape);
    await press("h");
    await until("the sidebar again", async () => (await cursor()).pane === "sidebar");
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
    await press(Keys.escape);
    await press(back);
    await until(`${back} goes back`, async () => (await hash()) === first);
    await until("NORMAL again", async () => (await mode()) === "NORMAL");
    // Ctrl-6 without Shift, as most people type Ctrl-^ in Vim.
    await press("6", [Keys.control]);
    await until("Ctrl-^ is the session before", async () => (await hash()) === second);
    await until("in its prompt", async () => (await mode()) === "INSERT");
    await press(Keys.escape);
    await press("gs");
    await session.waitFor("//*[@role='dialog']//input", "the session switcher");
    await press("first");
    await sleep(300);
    await shot("switcher");
    await press(Keys.enter);
    await until("the switcher opens what matches", async () => (await hash()) === first);
    done("]s, [s and Ctrl-^ move between sessions; gs is the switcher");

    await press(Keys.escape);
    await press("h");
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

    // --- A session by keys alone: trust, a request answered, the diff, a revert, usage ------
    const root = makeProject(home, sb.env);
    await addProject(root, "walk-project");
    await press(Keys.escape);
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
    await press(Keys.escape);
    await command("trust");
    await session.waitFor(
      "//*[@role='dialog']//*[contains(., 'cargo test*')]",
      "what it would load",
    );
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
    await press(Keys.escape);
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
    await session.waitFor(
      "//button[starts-with(normalize-space(), 'Apply')]",
      "the edit's request",
    );
    writeFileSync(file, original.replace('"hello"', '"hello from the keys"'));
    await press(Keys.escape);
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
    await session.waitFor(
      "//*[@role='dialog']//*[contains(., 'src/main.rs')]",
      "what would change",
    );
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

    await press(Keys.escape);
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

    await press(":");
    await press(`theme dark${Keys.enter}`);
    await until(":theme dark", async () => {
      return (await js<string>("return document.documentElement.dataset.theme;")) === "dark";
    });
    await shot("dark");
    await press(":");
    await press(`theme light${Keys.enter}`);
    await until(":theme light", async () => {
      return (await js<string>("return document.documentElement.dataset.theme;")) === "light";
    });
    await press(":");
    await press(`nosuchcommand${Keys.enter}`);
    await until("an unknown command says so", async () => {
      const said = await js<string>(
        `return document.querySelector("[data-testid=key-message]")?.textContent ?? "";`,
      );
      return said.includes("nosuchcommand");
    });
    done(":theme switches the theme; an unknown command says so in the bottom line");

    // The switch: off means no bottom line and no single-key command.
    await press(":");
    await press(`settings keyboard${Keys.enter}`);
    await until("Settings > Keyboard", async () => (await hash()) === "#/settings/keyboard");
    await js<null>(
      `document.evaluate("//label[normalize-space()='Vim keys']", document, null, 9, null)
         .singleNodeValue.control.focus(); return null;`,
    );
    await press(" ");
    await until("the bottom line is gone", async () => {
      return (await session.find(testId("bottom-line"))) === null;
    });
    await press("gu");
    await sleep(300);
    check((await hash()) === "#/settings/keyboard", "gu does nothing with the keys off");
    await shot("off");
    await press(" ");
    await session.waitFor(testId("bottom-line"), "the bottom line again");
    await js<null>("document.activeElement.blur(); return null;");
    await press("gu");
    await until("gu works again", async () => (await hash()).startsWith("#/usage"));
    done("the switch: off removes the bottom line and the keys, on brings them back");
  } catch (error) {
    failed = true;
    console.error(`  FAILED: ${error instanceof Error ? error.message : String(error)}`);
    try {
      execFileSync("import", ["-window", "root", join(out, "failed.png")], { env: sb.env });
    } catch {
      // No screenshot.
    }
  } finally {
    await s?.end().catch(() => {});
    server?.kill("SIGTERM");
    await sb.stop();
  }
  console.log(failed ? "keys: FAILED" : `keys: all ${step} steps passed`);
  process.exitCode = failed ? 1 : 0;
}

await main();
