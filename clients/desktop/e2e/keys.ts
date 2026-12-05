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
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { type Sandbox, startSandbox } from "./sandbox.ts";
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
      { env: sb.env, stdio: "ignore" },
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
