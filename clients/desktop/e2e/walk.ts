// The end-to-end walk: the built app, on a virtual display, against a real local server
// with the mock agent, driven through WebKitWebDriver the way a person would use it. Every
// step saves a screenshot of the whole virtual screen to the output directory.
//
//   node e2e/walk.ts <app executable>        (scripts/e2e.sh builds and runs it)
//
// Environment: AGENTCODE_BIN_DIR (the directory holding `agentcode`, put first on PATH),
// AGENTCODE_E2E_OUT (screenshots and logs; default e2e/output), AGENTCODE_E2E_KEEP=1 (keep the
// sandbox directory for a look afterwards).

import { execFileSync, spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { createConnection } from "node:net";
import { join, resolve } from "node:path";
import { promptEditorInTheApp } from "./editor-in-app.ts";
import {
  dataDirIsPrivate,
  linksOpenInTheBrowser,
  serverHasTheShellsEnvironment,
  type Walk,
  webSocketThroughTheShell,
  wordingIsTheApps,
} from "./host-steps.ts";
import { vimKeysInTheApp } from "./keys-in-app.ts";
import { makeProject, PROJECT_AGENT } from "./project.ts";
import { PROMPT_BOX, SESSION_PROMPT } from "./prompt.ts";
import { type Sandbox, serverEnvironments, startSandbox } from "./sandbox.ts";
import {
  COMMAND_LINES,
  editWithPause,
  multiLinePermission,
  STREAMED_TEXT,
  scriptPrompt,
  streamed,
} from "./scripts.ts";
import { MEASURE, type Measure, problems } from "./small-screens.ts";
import { Keys, Session, WebDriverError, xpathLiteral } from "./webdriver.ts";

const here = new URL(".", import.meta.url).pathname;
const app = resolve(process.argv[2] ?? join(here, "../src-tauri/target/debug/agentcode-desktop"));
const binDir = process.env.AGENTCODE_BIN_DIR;
const out = resolve(process.env.AGENTCODE_E2E_OUT ?? join(here, "output"));

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const text = (t: string, tag = "*") => `//${tag}[normalize-space()=${xpathLiteral(t)}]`;
const containing = (t: string, tag = "*") =>
  `//${tag}[contains(normalize-space(), ${xpathLiteral(t)})]`;
const inDialog = (title: string, rest: string) =>
  `//*[@role='dialog'][.//*[normalize-space()=${xpathLiteral(title)}]]${rest}`;

function check(ok: unknown, what: string): void {
  if (!ok) throw new Error(`check failed: ${what}`);
}

let sb: Sandbox;
let s: Session;
let shots = 0;

/** The whole virtual screen, after the page has had a moment to paint. */
async function shot(name: string): Promise<void> {
  await sleep(400);
  shots += 1;
  const file = join(out, `${String(shots).padStart(2, "0")}-${name}.png`);
  execFileSync("import", ["-window", "root", file], { env: sb.env });
  console.log(`    screenshot ${file}`);
}

/** Calls a shell command from the page, as the page itself does. */
function invoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  return s
    .runAsync<T>(
      `const done = arguments[arguments.length - 1];
     window.__TAURI_INTERNALS__.invoke(arguments[0], arguments[1])
       .then((r) => done({ ok: r }), (e) => done({ err: String(e) }));`,
      command,
      args,
    )
    .then((r) => {
      const v = r as { ok?: T; err?: string };
      if (v.err !== undefined) throw new Error(`${command}: ${v.err}`);
      return v.ok as T;
    });
}

/**
 * Clicks what `xpath` finds. WebKitWebDriver may report a stale element when the page
 * redrew the element between finding and clicking it, or when the click itself removed it
 * (a dialog's last button). So it is found again: if nothing matches any more, the click
 * happened; if something still does, that is clicked, and so on. Each step checks the
 * outcome.
 */
async function click(xpath: string, what = xpath): Promise<void> {
  let el = await s.waitFor(xpath, what);
  for (let attempt = 0; ; attempt += 1) {
    try {
      await s.click(el);
      return;
    } catch (error) {
      const stale = error instanceof WebDriverError && error.code === "stale element reference";
      if (!stale || attempt >= 5) throw error;
      const again = await s.find(xpath);
      if (again === null) return;
      el = again;
    }
  }
}

async function prompt(body: string): Promise<void> {
  const box = await s.waitFor(SESSION_PROMPT, "the prompt box");
  await s.type(box, body.replaceAll("\n", Keys.shift + Keys.enter + Keys.shift) + Keys.enter);
}

const walk: Walk = { s: () => s, sb: () => sb, click, shot, prompt, invoke };

const steps: [string, () => Promise<void>][] = [];
const step = (name: string, run: () => Promise<void>) => steps.push([name, run]);

let projectRoot = "";
let sessionHash = "";

/** The build time a program reports instead of its own (see crates/ac-cli/src/build_time.rs). */
const BUILT_AT = "AGENTCODE_TEST_BUILT_AT";

/** How the server started before the app, as an older version would have left it, ended. */
let olderServer: Promise<number | null> = Promise.resolve(null);

/**
 * Starts a server on the sandbox's socket that says it was built long ago, as the server an
 * older version of the app left running does, and waits until it accepts connections.
 */
async function startOlderServer(): Promise<void> {
  const program = binDir !== undefined ? join(binDir, "agentcode") : "agentcode";
  const child = spawn(program, ["serve", "--detached", "--no-probe"], {
    env: { ...sb.env, [BUILT_AT]: "1000" },
    stdio: "ignore",
  });
  olderServer = new Promise((done) => child.on("exit", (code) => done(code)));
  const socket = join(sb.env.XDG_RUNTIME_DIR ?? "", "agentcode", "agentcode.sock");
  for (let i = 0; i < 300; i++) {
    const accepted = await new Promise<boolean>((done) => {
      const c = createConnection(socket);
      c.on("connect", () => {
        c.destroy();
        done(true);
      });
      c.on("error", () => done(false));
    });
    if (accepted) return;
    await sleep(100);
  }
  throw new Error("the older server did not start");
}

step("the window opens and connects to this computer without a token", async () => {
  await s.waitFor(text("Connected to agentcode"), "the connection line", 30_000);
  const list = await invoke<{ servers: { url: string; token?: string }[] }>("servers_load");
  check(list.servers.length === 1, "one server");
  check(list.servers[0]?.url === "local://this-computer", "it is this computer");
  check(list.servers[0]?.token === undefined, "with no token");
  await shot("connected");
});

step("a server an older version left running was replaced by the app's own", async () => {
  // The app was connected in the step before: by then it had stopped the older server (it
  // was idle) and started its own program.
  const code = await Promise.race([olderServer, sleep(15_000).then(() => "running" as const)]);
  check(code === 0, `the older server stopped in order (${code})`);
  const servers = serverEnvironments(sb.root);
  check(servers.length === 1, `one server runs (${servers.length})`);
  check(
    !(servers[0] ?? []).some((v) => v.startsWith(`${BUILT_AT}=`)),
    "and it is not the older one",
  );
  check((await invoke<unknown>("local_server_outdated")) === null, "nothing is left to say");
  check((await s.find("//*[@data-desktop-outdated-server]")) === null, "and no notice is shown");
});

step("the app's data directory is private", () => dataDirIsPrivate(walk));

step("the server it started has the login shell's environment", () =>
  serverHasTheShellsEnvironment(walk),
);

step("the first launch asks about telemetry once, No by default", async () => {
  const dialog = "//*[@data-desktop-telemetry-question]";
  await s.waitFor(dialog, "the telemetry question");
  check(await s.run("return document.activeElement?.textContent === 'No'"), "No has the focus");
  await click(text("Show exactly what a report would contain", "button"));
  const report = await s.textOf("//section[@aria-label='The next report']/pre");
  check(report.includes("install_id"), "the report is shown");
  await shot("telemetry-question");
  await click(text("No", "button"));
  await s.waitGone(dialog);
  const settings = await invoke<Record<string, string>>("settings_load");
  check(settings["agentcode.desktop.telemetryAsked"] === "no", "the answer is recorded");
  const status = JSON.parse(sb.exec("agentcode", ["telemetry", "status", "--json"])) as {
    enabled: boolean;
    detail?: { prompted?: boolean };
  };
  check(!status.enabled && status.detail?.prompted === true, "the server has it as asked, off");
});

step("a new session with no project yet takes the project's directory right there", async () => {
  projectRoot = makeProject(sb.env.HOME ?? "", sb.env);
  await click(text("New session", "button"));
  const path = await s.waitFor(
    inDialog("New session", "//input[@placeholder='/home/me/code/app']"),
    "the project directory field",
  );
  const startDisabled = () =>
    s.run<boolean>(
      `return [...document.querySelectorAll("[role=dialog] button")]
         .find((b) => b.textContent.trim() === "Start session").disabled`,
    );
  check(await startDisabled(), "nothing to start in yet");
  await shot("new-session-no-project");
  await s.type(path, projectRoot);
  await click(inDialog("New session", text("Add project", "button")));
  await s.waitFor(inDialog("New session", "//select"), "the project chosen in the dialog");
  await s.waitFor(containing("walk-project"), "the project in the sidebar");
  await s.waitFor(text("Not trusted"), "its trust marker");
  check(!(await startDisabled()), "a session can be started in it");
  await shot("project-added");
});

step("the trust dialog shows the project's own configuration, and trusting it", async () => {
  await click(text("Review and trust…", "button"));
  // The dialog opens before what the project defines has been read.
  await s.waitFor(
    inDialog("Trust this project", containing("cargo test*")),
    "the allow rule in the trust dialog",
  );
  const body = await s.textOf(inDialog("Trust this project", ""), "trust dialog");
  check(body.includes("cargo test*"), "the allow rule is shown");
  check(body.includes(PROJECT_AGENT), "the project's agent is shown");
  await shot("trust-dialog");
  await click(text("Trust and load this configuration", "button"));
  await s.waitFor(containing("Trusted. Its configuration is loaded"), "trusted");
  await click(inDialog("Trust this project", text("Close", "button")));
  await s.waitFor(text(PROJECT_AGENT), "the project's agent in the agent list");
  await shot("new-session-dialog");
});

step("a session with the mock agent", async () => {
  await click("//*[@role='dialog']//label[contains(normalize-space(), 'Mock')]", "Mock");
  await click(text("Start session", "button"));
  await s.waitFor(SESSION_PROMPT, "the prompt box");
  sessionHash = await s.run<string>("return location.hash");
  check(sessionHash.startsWith("#/s/"), `a session route (${sessionHash})`);
});

step("the prompt editor is styled under the app's security policy, its block cursor drawn", () =>
  promptEditorInTheApp(walk, out),
);

step("a streamed reply", async () => {
  await s.run(`window.__walk = [];
    window.__walkTimer = setInterval(() => {
      // The reply's text so far: the last "Streaming check:" that is not the prompt's own.
      const t = document.body.innerText;
      const i = t.lastIndexOf("Streaming check:");
      const line = i < 0 ? "" : t.slice(i).split("\\n")[0];
      window.__walk.push(line.includes('"chunk"') ? 0 : line.length);
    }, 25);`);
  await prompt(scriptPrompt(streamed));
  await s.waitUntil("return window.__walk.some((n) => n > 20 && n < 80)", "part of the reply");
  await shot("reply-streaming");
  await s.waitFor(containing("the window shows it growing before the turn ends."), "the reply");
  const lengths = await s.run<number[]>("clearInterval(window.__walkTimer); return window.__walk");
  const distinct = new Set(lengths.filter((n) => n > 0));
  check(distinct.size >= 5, `the reply grew in pieces (${distinct.size} lengths seen)`);
  check(Math.min(...distinct) < STREAMED_TEXT.length / 2, "starting from a small part");
  await shot("reply-done");
});

step("a permission request with a multi-line command, answered", async () => {
  await prompt(scriptPrompt(multiLinePermission));
  await s.waitFor(containing("3 lines"), "the command's line count");
  for (const line of COMMAND_LINES) await s.waitFor(text(line), `the line ${line}`);
  await shot("permission-request");
  await click(text("Allow once", "button"));
  await s.waitFor(text("Ran it (allow)."), "the agent's reply after the answer");
  await shot("permission-answered");
});

step("a question, answered", async () => {
  await prompt("script: question\nwhich branch?");
  await s.waitFor(text("Which branch should I use?"), "the question");
  await click("//label[normalize-space()='dev']//input", "the option dev");
  await s.type(await s.waitFor("//input[@aria-label='Anything else?']"), "no, thanks");
  await shot("question");
  await click(text("Answer", "button"));
  await s.waitFor(containing("You answered:"), "the agent's reply to the answers");
  await shot("question-answered");
});

step("links in agent output open in the browser, the address shown first when it must be", () =>
  linksOpenInTheBrowser(walk),
);

step("a notification while the window is in the background opens its session", async () => {
  if (sb.notifyLog === null) {
    console.log("    skipped: no python3 with PyGObject for the stand-in notification server");
    return;
  }
  const focus = spawn("python3", [join(here, "focus.py")], {
    env: sb.env,
    stdio: ["ignore", "pipe", "inherit"],
  });
  try {
    await new Promise<void>((done) => focus.stdout?.once("data", () => done()));
    await sleep(300);
    check(!(await s.run<boolean>("return document.hasFocus()")), "the window is in the background");
    await prompt("script: permission\nclean up");
    await s.waitFor(text("Allow once", "button"), "the request");
    await s.run("location.hash = '#/usage'");
    const note = await waitForNote("Waiting for your answer");
    await shot("notification-shown");
    execFileSync(
      "gdbus",
      [
        "call",
        "--session",
        "--dest",
        "org.freedesktop.Notifications",
        "--object-path",
        "/org/freedesktop/Notifications",
        "--method",
        "dev.agentcode.Test.Click",
        String(note.id),
      ],
      { env: sb.env },
    );
    await s.waitUntil(`return location.hash === ${JSON.stringify(sessionHash)}`, "the session");
    await s.waitFor(text("Deny", "button"), "the request again");
    await shot("notification-clicked");
    await click(text("Deny", "button"));
    await s.waitFor(containing("Permission denied"), "the agent's reply");
  } finally {
    focus.kill();
  }
});

async function waitForNote(title: string): Promise<{ id: number; body: string }> {
  for (let i = 0; i < 100; i++) {
    const lines = readFileSync(sb.notifyLog ?? "", "utf8")
      .trim()
      .split("\n")
      .filter(Boolean);
    const notes = lines.map((l) => JSON.parse(l) as { id: number; summary: string; body: string });
    const found = notes.find((n) => n.summary === title);
    if (found !== undefined) return found;
    await sleep(100);
  }
  throw new Error(`no notification "${title}"`);
}

step("a diff, and reverting it", async () => {
  const file = join(projectRoot, "src", "main.rs");
  const before = readFileSync(file, "utf8");
  await prompt(scriptPrompt(editWithPause));
  await s.waitFor("//button[starts-with(normalize-space(), 'Apply')]", "the edit's request");
  writeFileSync(file, before.replace('"hello"', '"hello from the walk"'));
  await click("//button[starts-with(normalize-space(), 'Apply')]");
  await s.waitFor(text("Edited src/main.rs."), "the turn's end");
  await click(text("Changes", "button"), "the Changes tab");
  await click(containing("src/main.rs", "button"), "the changed file");
  await s.waitFor(containing("hello from the walk"), "the diff");
  await shot("changes");
  await click("(//button[starts-with(@aria-label, 'Revert to before')])[last()]", "Revert");
  await s.waitFor(inDialog("Files that will change", containing("src/main.rs")), "the preview");
  await shot("revert-dialog");
  await click("//*[@role='dialog']//button[starts-with(normalize-space(), 'Revert files')]");
  await s.waitFor(text("Done", "button"), "the result");
  check(readFileSync(file, "utf8") === before, "the file is restored on disk");
  await shot("reverted");
  await click(text("Done", "button"));
});

step("the usage page", async () => {
  await click("//a[normalize-space()='Usage']", "Usage");
  await s.waitFor(containing("Mock"), "usage by agent");
  await shot("usage");
});

step("the settings pages, the desktop one included", async () => {
  await click("//a[normalize-space()='Settings']", "Settings");
  const pages = await s.run<string[]>(
    "return [...document.querySelectorAll('a[href^=\"#/settings/\"]')].map((a) => a.getAttribute('href'))",
  );
  check(pages.includes("#/settings/desktop"), `a Desktop page (${pages.join(", ")})`);
  for (const href of pages) {
    await s.run(`location.hash = ${JSON.stringify(href)}`);
    await sleep(300);
    const body = await s.bodyText();
    check(!body.includes("could not be shown"), `${href} renders`);
    await shot(`settings-${href.split("/").pop()}`);
  }
  await s.run("location.hash = '#/settings/desktop'");
  await s.waitFor(containing("Notify me when a session"), "the notifications switch");
  await s.waitFor(containing(join(sb.env.XDG_RUNTIME_DIR ?? "", "agentcode")), "the socket path");
  // The web app's own server dialog takes the desktop's addresses, without a token.
  await s.run("location.hash = '#/settings/servers'");
  await click(containing("Add server", "button"));
  const address = await s.waitFor(inDialog("Add a server", "//input[@autocomplete='url']"));
  await s.type(address, "ssh://-oProxyCommand=sh");
  await click(inDialog("Add a server", text("Connect", "button")));
  await s.waitFor(containing("ssh://user@host"), "the address is refused");
  await s.clear(address);
  await s.type(address, "ssh://walk-host");
  await s.waitFor("//*[@data-testid='server-tokenless']", "no token asked for ssh");
  await shot("server-dialog-ssh");
  // Not connecting: that would run ssh.
  await click(inDialog("Add a server", text("Cancel", "button")));
});

step("the Vim keys in the app: the Keyboard page, the keys a browser keeps, :restart", () =>
  vimKeysInTheApp(walk, out),
);

step("the Servers page and the server dialog say where tokens really are", () =>
  wordingIsTheApps(walk),
);

step("a WebSocket server is reached only through the shell", () => webSocketThroughTheShell(walk));

step("the window stays on the app's page", async () => {
  // A script (or a link without a target) sending the window elsewhere is refused by the
  // shell's navigation guard. Port 9 on this machine: nothing is reached even if it loaded.
  const origin = await s.run<string>("return location.origin");
  await s.run("location.href = 'http://127.0.0.1:9/'");
  await sleep(1000);
  const now = await s.run<string>("return location.origin");
  check(now === origin, `still on ${origin} (now ${now})`);
  await s.waitFor(text("Connected to agentcode"), "the app, still running");
  // A new window (a link in agent output opens in one) is refused as well.
  check((await s.run<unknown>("return window.open('http://127.0.0.1:9/')")) === null, "no window");
});

step("the window at its smallest size (480 x 560)", async () => {
  await s.setWindowSize(480, 560);
  await s.run(`location.hash = ${JSON.stringify(sessionHash)}`);
  await s.waitFor(SESSION_PROMPT, "the prompt box");
  await shot("small-session");
  const overflow = await s.run<number>(
    "return document.documentElement.scrollWidth - document.documentElement.clientWidth",
  );
  check(overflow <= 0, `nothing wider than the window (${overflow}px over)`);
  // The conversation keeps room between the tabs and the prompt box.
  const room = await s.run<number>(`
    const tab = [...document.querySelectorAll('[role="tab"]')].find((t) => t.textContent === "Conversation");
    const box = ${PROMPT_BOX};
    return tab && box ? box.getBoundingClientRect().top - tab.getBoundingClientRect().bottom : -1;`);
  check(room >= 100, `the conversation has room (${room}px)`);
  // With a request open: the conversation, the request and the prompt box all keep room.
  await prompt(scriptPrompt(multiLinePermission));
  await s.waitFor(text("Allow once", "button"), "the request");
  await sleep(300);
  const m = await s.run<Measure>(MEASURE, false);
  const found = problems(m);
  check(found.length === 0, `the session is usable with a request open: ${found.join("; ")}`);
  await shot("small-session-request");
  await click(text("Deny", "button"));
  await s.waitFor(containing("Not run"), "the agent's reply");
  await s.run("location.hash = '#/settings/desktop'");
  await shot("small-settings");
  await s.setWindowSize(1200, 800);
});

step("a second launch does not ask again and finds the running server", async () => {
  await s.end();
  s = await Session.start(sb.driver, app);
  await s.waitFor(text("Connected to agentcode"), "the connection line", 30_000);
  await s.waitFor(containing("walk-project"), "the project");
  await sleep(1500);
  check((await s.find("//*[@data-desktop-telemetry-question]")) === null, "no question");
  await shot("second-launch");
});

async function main(): Promise<void> {
  sb = await startSandbox({ pathPrepend: binDir !== undefined ? [binDir] : [], out });
  let failed = false;
  try {
    console.log(`walk: app ${app}, display ${sb.display}, output ${out}`);
    await startOlderServer();
    s = await Session.start(sb.driver, app);
    for (const [name, run] of steps) {
      console.log(`- ${name}`);
      try {
        await run();
      } catch (error) {
        failed = true;
        console.error(`  FAILED: ${error instanceof Error ? error.message : String(error)}`);
        await shot("failed").catch(() => {});
        writeFileSync(join(out, "failed-page.txt"), await s.bodyText().catch(() => ""));
        break;
      }
    }
    await s.end().catch(() => {});
  } finally {
    const log = join(sb.env.XDG_DATA_HOME ?? "", "agentcode", "server.log");
    try {
      writeFileSync(join(out, "server.log"), readFileSync(log));
    } catch {
      // No server was started.
    }
    await sb.stop();
  }
  console.log(failed ? "walk: FAILED" : `walk: all ${steps.length} steps passed`);
  process.exitCode = failed ? 1 : 0;
}

await main();
