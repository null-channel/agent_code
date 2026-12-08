// The web UI in a browser at phone sizes and at the desktop app's smallest window: a session
// with an open permission request must keep a usable conversation area, and the prompt box
// must stay on screen. The browser is WebKit's MiniBrowser (the engine the desktop app uses),
// driven through WebKitWebDriver on a virtual display, in the walk's sandbox, against a real
// server (`agentcode serve --listen 127.0.0.1:<port> --web <clients/web/dist>`) with the mock
// agent.
//
//   node e2e/small-screens.ts            (needs clients/web/dist: pnpm --filter @agentcode/web build)
//
// Environment: AGENTCODE_BIN_DIR (the directory holding `agentcode`), AGENTCODE_E2E_OUT
// (screenshots; default e2e/output/small-screens), MINIBROWSER (default
// /usr/lib/webkit2gtk-4.1/MiniBrowser).

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { Chrome, findChrome } from "./chrome.ts";
import { makeProject } from "./project.ts";
import { PROMPT_BOX, SESSION_PROMPT } from "./prompt.ts";
import { type Sandbox, startSandbox } from "./sandbox.ts";
import { multiLinePermission, scriptPrompt } from "./scripts.ts";
import { CONNECTED_SERVER, Keys, Session, xpathLiteral } from "./webdriver.ts";

const here = new URL(".", import.meta.url).pathname;
const webDist = resolve(here, "../../web/dist");
const binDir = process.env.AGENTCODE_BIN_DIR;
const out = resolve(process.env.AGENTCODE_E2E_OUT ?? join(here, "output", "small-screens"));
const browser = process.env.MINIBROWSER ?? "/usr/lib/webkit2gtk-4.1/MiniBrowser";

/** Width x height: phones upright and on their side, and the desktop app's smallest window. */
export const SIZES: readonly (readonly [number, number, string])[] = [
  [320, 568, "small phone"],
  [360, 640, "phone"],
  [390, 844, "tall phone"],
  [480, 560, "desktop app's smallest window"],
  [667, 375, "phone on its side"],
];

/** True phone viewports for Chrome (CSS pixels). */
export const PHONES: readonly (readonly [number, number, string])[] = [
  [320, 568, "small phone"],
  [360, 640, "phone"],
  [390, 844, "tall phone"],
  [568, 320, "small phone on its side"],
];

/**
 * The conversation's least height at a window height: a fifth of it, at least 60 px and at
 * most 120 px. Below `SCROLL_BELOW` the session view may scroll to show the prompt box; above
 * it, the prompt box must be on screen as it is.
 */
export function leastRoom(height: number): number {
  return Math.min(120, Math.max(60, Math.round(height / 5)));
}
const SCROLL_BELOW = 480;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const text = (t: string, tag = "*") => `//${tag}[normalize-space()=${xpathLiteral(t)}]`;
const containing = (t: string, tag = "*") =>
  `//${tag}[contains(normalize-space(), ${xpathLiteral(t)})]`;
const inDialog = (title: string, rest: string) =>
  `//*[@role='dialog'][.//*[normalize-space()=${xpathLiteral(title)}]]${rest}`;

function freePort(): Promise<number> {
  return new Promise((done, fail) => {
    const server = createServer();
    server.on("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const a = server.address();
      server.close(() => done(typeof a === "object" && a !== null ? a.port : 0));
    });
  });
}

/** What the session view measures at the current size. */
export const MEASURE = `
  const scroll = arguments[0];
  if (scroll) ${PROMPT_BOX}?.scrollIntoView({ block: "nearest" });
  const rect = (el) => (el ? el.getBoundingClientRect() : null);
  const timeline = rect(document.querySelector('[data-slot="timeline"]'));
  const requests = rect(document.querySelector('[data-slot="requests"]'));
  const box = rect(${PROMPT_BOX});
  const answer = [...document.querySelectorAll("button")].find((b) => b.textContent === "Allow once");
  return {
    width: window.innerWidth,
    height: window.innerHeight,
    overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    timeline: timeline ? Math.round(timeline.height) : -1,
    requests: requests ? Math.round(requests.height) : -1,
    boxTop: box ? Math.round(box.top) : -1,
    boxBottom: box ? Math.round(box.bottom) : -1,
    answer: answer ? Math.round(answer.getBoundingClientRect().height) : -1,
  };`;

export interface Measure {
  width: number;
  height: number;
  overflowX: number;
  timeline: number;
  requests: number;
  boxTop: number;
  boxBottom: number;
  answer: number;
}

/** What is wrong with the session view at a size, or an empty list. */
export function problems(m: Measure): string[] {
  const found: string[] = [];
  const least = leastRoom(m.height);
  if (m.overflowX > 0) found.push(`${m.overflowX}px wider than the window`);
  if (m.timeline < least) found.push(`the conversation is ${m.timeline}px tall (< ${least})`);
  if (m.boxTop < 0 || m.boxBottom > m.height) {
    found.push(`the prompt box is off screen (${m.boxTop}..${m.boxBottom} of ${m.height})`);
  }
  if (m.requests >= 0 && m.requests < 60) found.push(`the request has ${m.requests}px`);
  return found;
}

async function main(): Promise<void> {
  if (!existsSync(join(webDist, "index.html"))) {
    console.error(`small-screens: no ${webDist}; run pnpm --filter @agentcode/web build`);
    process.exitCode = 2;
    return;
  }
  const sb: Sandbox = await startSandbox({
    pathPrepend: binDir !== undefined ? [binDir] : [],
    out,
  });
  let server: ChildProcess | null = null;
  let s: Session | null = null;
  let chrome: Chrome | null = null;
  let failed = 0;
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
    console.log(`small-screens: server ${url}, display ${sb.display}, output ${out}`);
    s = await Session.start(sb.driver, browser, ["--automation"]);
    const session = s;
    const shot = async (name: string) => {
      await sleep(400);
      const file = join(out, `${name}.png`);
      execFileSync("import", ["-window", "root", file], { env: sb.env });
      console.log(`    screenshot ${file}`);
    };
    await session.setWindowSize(1200, 800);
    await session.go(url);
    // A browser on loopback still needs a token.
    const tokenFile = join(sb.root, "token");
    sb.exec("agentcode", [
      "token",
      "create",
      "--no-start",
      ...["--scope", "read", "--scope", "operate", "--scope", "admin"],
      ...["--save", tokenFile],
      "small-screens",
    ]);
    await session.click(await session.waitFor(text("Change token", "button"), "Change token"));
    const field = await session.waitFor("//*[@role='dialog']//input[@type='password']", "token");
    await session.type(field, readFileSync(tokenFile, "utf8").trim());
    await session.click(await session.waitFor(`//*[@role='dialog']${text("Connect", "button")}`));
    await session.waitFor(CONNECTED_SERVER, "connected", 30_000);
    const root = makeProject(sb.env.HOME ?? "", sb.env);
    await session.click(await session.waitFor(text("Add project", "button")));
    await session.type(
      await session.waitFor(inDialog("Add a project", "//input[@required]")),
      root,
    );
    await session.click(
      await session.waitFor(inDialog("Add a project", text("Add project", "button"))),
    );
    await session.waitFor(containing("walk-project"), "the project");
    await session.click(await session.waitFor(text("New session", "button")));
    await session.click(await session.waitFor(text("Review and trust…", "button")));
    await session.click(await session.waitFor(text("Trust and load this configuration", "button")));
    await session.click(
      await session.waitFor(inDialog("Trust this project", text("Close", "button"))),
    );
    await session.click(
      await session.waitFor("//*[@role='dialog']//label[contains(normalize-space(), 'Mock')]"),
    );
    await session.click(await session.waitFor(text("Start session", "button")));
    const box = await session.waitFor(SESSION_PROMPT, "the prompt box");
    // A few replies first, so the conversation has something to show.
    for (let i = 1; i <= 3; i++) {
      await session.type(box, `hello ${i}${Keys.enter}`);
      await sleep(600);
    }
    await session.type(box, scriptPrompt(multiLinePermission) + Keys.enter);
    await session.waitFor(text("Allow once", "button"), "the request");
    for (const [width, height, name] of SIZES) {
      await session.setWindowSize(width, height);
      await sleep(500);
      const m = await session.run<Measure>(MEASURE, height < SCROLL_BELOW);
      const found = problems(m);
      console.log(`- ${width}x${height} (${name}): ${JSON.stringify(m)}`);
      await shot(`${width}x${height}`);
      for (const p of found) console.error(`  FAILED: ${p}`);
      failed += found.length;
    }
    // The same session in Chrome at true phone sizes.
    const chromeBinary = findChrome(sb.env.PATH ?? "");
    if (chromeBinary === null) {
      console.log("- Chrome: skipped (none installed; set CHROME)");
    } else {
      const hash = await session.run<string>("return location.hash");
      chrome = await Chrome.start(chromeBinary, sb.root, sb.env);
      await chrome.go(url);
      await chrome.run(
        `localStorage.setItem("agentcode.web.servers.v1", JSON.stringify({
          servers: [{ id: "page", name: "here", url: arguments[0], token: arguments[1] }],
          currentId: "page",
        }));`,
        `ws://127.0.0.1:${port}/ws`,
        readFileSync(tokenFile, "utf8").trim(),
      );
      // Only the hash differs: load the page again so it reads the stored token.
      await chrome.run("location.hash = arguments[0]; location.reload();", hash);
      await sleep(2500);
      for (const [width, height, name] of PHONES) {
        await chrome.viewport(width, height);
        const m = await chrome.run<Measure>(MEASURE, height < SCROLL_BELOW);
        const found = problems(m);
        console.log(`- Chrome ${width}x${height} (${name}): ${JSON.stringify(m)}`);
        const file = join(out, `chrome-${width}x${height}.png`);
        await chrome.screenshot(file);
        console.log(`    screenshot ${file}`);
        for (const p of found) console.error(`  FAILED: ${p}`);
        failed += found.length;
      }
    }
  } catch (error) {
    failed += 1;
    console.error(`  FAILED: ${error instanceof Error ? error.message : String(error)}`);
    console.error(await s?.bodyText().catch(() => ""));
  } finally {
    chrome?.stop();
    await s?.end().catch(() => {});
    server?.kill("SIGTERM");
    await sb.stop();
  }
  console.log(failed === 0 ? "small-screens: all sizes passed" : "small-screens: FAILED");
  process.exitCode = failed === 0 ? 0 : 1;
}

if (process.argv[1] === new URL(import.meta.url).pathname) await main();
