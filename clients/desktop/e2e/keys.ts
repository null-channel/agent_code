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
import { promptEditorSteps } from "./keys/editor-steps.ts";
import { engineSteps, lastSteps } from "./keys/engine-steps.ts";
import { longConversation } from "./keys/long-steps.ts";
import { plainTypingSteps } from "./keys/plain-steps.ts";
import { sessionSteps } from "./keys/session-steps.ts";
import { shellSteps } from "./keys/shell-steps.ts";
import { makeWalk, sleep, text } from "./keys/walk.ts";
import { type Sandbox, startSandbox } from "./sandbox.ts";
import { CONNECTED_SERVER, Keys, Session } from "./webdriver.ts";

const here = new URL(".", import.meta.url).pathname;
const webDist = resolve(here, "../../web/dist");
const binDir = process.env.AGENTCODE_BIN_DIR;
const out = resolve(process.env.AGENTCODE_E2E_OUT ?? join(here, "output", "keys"));
const browser = process.env.MINIBROWSER ?? "/usr/lib/webkit2gtk-4.1/MiniBrowser";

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
  let steps = 0;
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
    const w = makeWalk(session, sb, out);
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
    await session.waitFor(CONNECTED_SERVER, "connected", 30_000);
    // From here on, keys only (but for one click, in plain-steps.ts).
    await engineSteps(w);
    await shellSteps(w);
    await sessionSteps(w);
    await longConversation(w);
    await promptEditorSteps(w);
    await plainTypingSteps(w);
    await lastSteps(w);
    steps = w.steps();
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
  console.log(failed ? "keys: FAILED" : `keys: all ${steps} steps passed`);
  process.exitCode = failed ? 1 : 0;
}

await main();
