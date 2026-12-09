// Two computers and git, in a browser against real servers: a second computer added in
// Settings > Computers, a repository cloned here and then on the other computer where a
// session starts, one bar for both checkouts, Push and "Push after every turn" on the other
// computer, the other computer lost and back, and a new project made from a name with a
// GitHub repository.
//
// Nothing real is reached. The second computer is a second `agentcode serve` in directories
// of its own in the walk's sandbox; `ssh` is a script (`AGENTCODE_SSH`) that runs the given
// command with that server's environment; the repository's remote is a bare repository in
// the sandbox; `gh` is a script (`[projects] gh`) that makes one more bare repository.
//
//   node e2e/machines.ts           (needs clients/web/dist: pnpm --filter @agentcode/web build)
//
// Environment: AGENTCODE_BIN_DIR (the directory holding `agentcode`), AGENTCODE_E2E_OUT
// (screenshots; default e2e/output/machines), MINIBROWSER (default
// /usr/lib/webkit2gtk-4.1/MiniBrowser).

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { PROMPT, SESSION_PROMPT } from "./prompt.ts";
import { type Sandbox, startSandbox } from "./sandbox.ts";
import { CONNECTED_SERVER, Keys, Session, WebDriverError, xpathLiteral } from "./webdriver.ts";

const here = new URL(".", import.meta.url).pathname;
const webDist = resolve(here, "../../web/dist");
const binDir = process.env.AGENTCODE_BIN_DIR;
const out = resolve(process.env.AGENTCODE_E2E_OUT ?? join(here, "output", "machines"));
const browser = process.env.MINIBROWSER ?? "/usr/lib/webkit2gtk-4.1/MiniBrowser";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const text = (t: string, tag = "*") => `//${tag}[normalize-space()=${xpathLiteral(t)}]`;
const inDialog = (title: string, rest: string) =>
  `//*[@role='dialog'][.//*[normalize-space()=${xpathLiteral(title)}]]${rest}`;
const section = (project: string) => `//section[@aria-label=${xpathLiteral(project)}]`;
const sessionLink = (project: string, title: string) =>
  `${section(project)}//a[@data-session-id][contains(normalize-space(), ${xpathLiteral(title)})]`;
const computer = (name: string) =>
  `//li[@data-testid='computer'][.//p[normalize-space()=${xpathLiteral(name)}]]`;
const NEW_PROJECT = "//*[@role='dialog']//input[@data-testid='new-project-field']";
const START = "//form[@aria-label='New session']";
const PUSH = "//*[@data-testid='push-button']";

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

function script(path: string, body: string): string {
  writeFileSync(path, `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  return path;
}

const GIT_CONFIG =
  "[user]\n\tname = walk\n\temail = walk@example.invalid\n[init]\n\tdefaultBranch = main\n";

async function main(): Promise<void> {
  if (!existsSync(join(webDist, "index.html"))) {
    console.error(`machines: no ${webDist}; run pnpm --filter @agentcode/web build`);
    process.exitCode = 2;
    return;
  }
  const sb: Sandbox = await startSandbox({
    pathPrepend: binDir !== undefined ? [binDir] : [],
    out,
  });
  let near: ChildProcess | null = null;
  let far: ChildProcess | null = null;
  let s: Session | null = null;
  let failed = 0;
  let step = 0;
  const done = (what: string) => console.log(`${String(++step).padStart(2)}. ${what}`);
  try {
    // --- The two computers -----------------------------------------------------------------
    const home = sb.env.HOME ?? "";
    const farRoot = join(sb.root, "far");
    const farDir = (name: string, mode = 0o755) => {
      const p = join(farRoot, name);
      mkdirSync(p, { recursive: true, mode });
      return p;
    };
    const farEnv: Record<string, string> = {
      ...sb.env,
      HOME: farDir("home"),
      XDG_CONFIG_HOME: farDir("config"),
      XDG_DATA_HOME: farDir("data"),
      XDG_CACHE_HOME: farDir("cache"),
      XDG_RUNTIME_DIR: farDir("run", 0o700),
    };
    const farHome = farEnv.HOME ?? "";

    // `gh`: `repo create <name> ... --source <dir> --remote origin --push` makes a bare
    // repository in the sandbox, names it `origin` and pushes to it.
    const ghLog = join(sb.root, "gh.log");
    const hosted = join(sb.root, "remotes", "github");
    mkdirSync(hosted, { recursive: true });
    const gh = script(
      join(sb.root, "walk-gh"),
      `echo "$*" >> ${ghLog}
[ "$1 $2" = "repo create" ] || { echo "walk-gh: $1 $2 is not played" >&2; exit 1; }
name="$3"; shift 3
while [ $# -gt 0 ]; do
  case "$1" in --source) dir="$2"; shift 2 ;; *) shift ;; esac
done
git init -q --bare -b main "${hosted}/$name.git" || exit 1
git -C "$dir" remote add origin "${hosted}/$name.git" || exit 1
git -C "$dir" push -q -u origin HEAD || exit 1
echo "https://github.com/walk/$name"`,
    );
    for (const env of [sb.env, farEnv]) {
      writeFileSync(join(env.HOME ?? "", ".gitconfig"), GIT_CONFIG);
      const config = join(env.XDG_CONFIG_HOME ?? "", "agentcode");
      mkdirSync(config, { recursive: true });
      writeFileSync(join(config, "config.toml"), `[projects]\ngh = "${gh}"\n`);
    }

    // `ssh`: only `devbox` answers, and only while it is not marked down. What ssh would
    // run on the other computer runs here with that computer's environment.
    const downFlag = join(sb.root, "devbox-down");
    const sshPid = join(sb.root, "ssh.pid");
    const exports = Object.entries(farEnv)
      .map(([k, v]) => `export ${k}='${v}'`)
      .join("\n");
    const ssh = script(
      join(sb.root, "walk-ssh"),
      `while [ $# -gt 0 ] && [ "$1" != "--" ]; do shift; done
shift
host="$1"; shift
if [ "$host" != "devbox" ]; then
  echo "ssh: Could not resolve hostname $host: Name or service not known" >&2
  exit 255
fi
if [ -e ${downFlag} ]; then
  echo "ssh: connect to host devbox port 22: Connection refused" >&2
  exit 255
fi
echo $$ > ${sshPid}
${exports}
exec sh -c "$*"`,
    );

    // The repository: a bare one with a first commit on main.
    const bare = join(sb.root, "remotes", "webapp.git");
    const seed = join(sb.root, "seed");
    mkdirSync(seed, { recursive: true });
    const git = (cwd: string, ...args: string[]) =>
      execFileSync("git", args, { cwd, env: sb.env, encoding: "utf8" }).trim();
    git(sb.root, "init", "-q", "--bare", "-b", "main", bare);
    git(seed, "init", "-q", "-b", "main");
    writeFileSync(join(seed, "README.md"), "# webapp\n");
    git(seed, "add", "-A");
    git(seed, "commit", "-qm", "start");
    git(seed, "push", "-q", bare, "main");
    const commits = (repo: string, branch = "main") =>
      Number(git(sb.root, "--git-dir", repo, "rev-list", "--count", branch));
    const subject = (repo: string) =>
      git(sb.root, "--git-dir", repo, "log", "-1", "--format=%s", "main");

    const startFar = () => spawn("agentcode", ["serve"], { env: farEnv, stdio: "ignore" });
    far = startFar();
    const farSocket = join(farEnv.XDG_RUNTIME_DIR ?? "", "agentcode", "agentcode.sock");
    for (let i = 0; !existsSync(farSocket); i++) {
      if (i > 100) throw new Error("the other computer's server did not start");
      await sleep(100);
    }
    const port = await freePort();
    near = spawn("agentcode", ["serve", "--listen", `127.0.0.1:${port}`, "--web", webDist], {
      env: { ...sb.env, AGENTCODE_SSH: ssh },
      stdio: "ignore",
    });
    const url = `http://127.0.0.1:${port}/`;
    for (let i = 0; ; i++) {
      try {
        if ((await fetch(`${url}healthz`)).ok) break;
      } catch (error) {
        if (i > 100) throw error;
      }
      await sleep(100);
    }
    console.log(`machines: server ${url}, display ${sb.display}, output ${out}`);

    s = await Session.start(sb.driver, browser, ["--automation"]);
    const session = s;
    const shot = async (name: string) => {
      await sleep(400);
      const file = join(out, `${name}.png`);
      execFileSync("import", ["-window", "root", file], { env: sb.env });
      console.log(`    screenshot ${file}`);
    };
    const click = async (xpath: string, what = xpath) => {
      for (let attempt = 0; ; attempt++) {
        try {
          await session.click(await session.waitFor(xpath, what));
          return;
        } catch (error) {
          const stale = error instanceof WebDriverError && error.code.startsWith("stale");
          if (!stale || attempt >= 4) throw error;
          await sleep(200);
        }
      }
    };
    const go = (hash: string) => session.run(`location.hash = ${JSON.stringify(hash)};`);
    const until = async (what: string, check: () => boolean, timeoutMs = 20_000) => {
      for (const end = Date.now() + timeoutMs; !check(); ) {
        if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
        await sleep(200);
      }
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
      "machines",
    ]);
    await click(text("Change token", "button"));
    const token = await session.waitFor("//*[@role='dialog']//input[@type='password']", "token");
    await session.type(token, readFileSync(tokenFile, "utf8").trim());
    await click(`//*[@role='dialog']${text("Connect", "button")}`);
    await session.waitFor(CONNECTED_SERVER, "connected", 30_000);

    // --- The title bar and Settings > Connection -------------------------------------------
    const switcher = await session.run<number>(
      `return document.querySelectorAll("header [aria-haspopup='listbox'], header select").length;`,
    );
    if (switcher !== 0) throw new Error("the title bar still has something to switch servers");
    await go("#/settings/servers");
    await session.waitFor(
      "//*[self::h1 or self::h2][normalize-space()='Connection']",
      "the Connection page",
    );
    await session.waitFor("//*[@data-testid='connection-state']", "how the connection is doing");
    done("no server switcher in the title bar; Settings > Connection says how it is connected");

    // --- Settings > Computers --------------------------------------------------------------
    await go("#/settings/computers");
    const host = await session.waitFor(
      "//form[@data-testid='add-computer']//input",
      "the SSH host field",
    );
    await session.type(host, `devbox${Keys.enter}`);
    await session.waitFor(
      `${computer("devbox")}[@data-status='connected']`,
      "devbox connected",
      30_000,
    );
    await shot("1-computers");
    done("a computer is added by its SSH host and connects");

    await session.type(
      await session.waitFor("//form[@data-testid='add-computer']//input"),
      `nowhere${Keys.enter}`,
    );
    const failing = `${computer("nowhere")}[not(@data-status='connected')]`;
    await session.waitFor(
      `${failing}//*[@data-testid='computer-status'][contains(., 'Could not resolve hostname')]`,
      "what ssh said about a host that does not answer",
      30_000,
    );
    await shot("2-computer-not-connected");
    await click(`${computer("nowhere")}${text("Remove", "button")}`);
    await click(inDialog("Remove this computer?", text("Remove", "button")));
    await session.waitGone(computer("nowhere"), "the removed computer");
    done("a host that does not answer shows what ssh said; it is removed after a question");

    // --- A repository, cloned here ---------------------------------------------------------
    await click(text("Add project", "button"));
    await session.type(
      await session.waitFor(NEW_PROJECT, "the new-project field"),
      `file://${bare}`,
    );
    await session.waitFor(`${NEW_PROJECT}[@data-kind='url']`, "the field reading a repository");
    await click(inDialog("New project", text("Clone", "button")));
    await session.waitFor(section("webapp"), "webapp in the sidebar", 60_000);
    if (!existsSync(join(home, "code", "webapp", "README.md"))) {
      throw new Error("the repository was not cloned to ~/code/webapp");
    }
    done("a repository's address in the one field clones it to ~/code and adds the project");

    // --- A session here, then one on the other computer ------------------------------------
    await click(`${section("webapp")}//*[@data-testid='project-heading']//a`);
    await session.waitFor(`${START}${PROMPT}`, "the project page's prompt box");
    const pickAgent = () =>
      session.run(
        `const select = document.querySelector("form[aria-label='New session'] select");
         const line = [...select.options].find((o) => o.textContent.startsWith("Mock"));
         select.value = line.value;
         select.dispatchEvent(new Event("change", { bubbles: true }));`,
      );
    const runOnOptions = `[...(document.querySelector("[data-testid='run-on'] select")?.options ?? [])]
      .map((o) => o.textContent)`;
    await session.waitUntil(
      `const got = ${runOnOptions};
       return got.length === 2 && got[1] === "devbox (will clone)";`,
      "Run on offering this computer and devbox, which will clone",
    );
    await pickAgent();
    // Under the project's name: where it is, by computer. So far only here.
    await session.waitUntil(
      `const lines = [...document.querySelectorAll("[data-testid='project-where']")]
         .map((li) => [...li.children].map((c) => c.textContent));
       const here = ${runOnOptions}[0];
       return lines.length === 1 && lines[0][0] === here && lines[0][1].endsWith("/code/webapp");`,
      "the project's page saying which computer its checkout is on",
    );
    await shot("3-run-on");
    await session.type(await session.waitFor(`${START}${PROMPT}`), `First here${Keys.enter}`);
    await session.waitFor(sessionLink("webapp", "First here"), "the session on this computer");
    await session.waitFor(SESSION_PROMPT, "the session open");
    done("Run on is offered beside the agent; a session starts on this computer as before");

    await click(`${section("webapp")}//*[@data-testid='project-heading']//a`);
    await session.waitFor(`${START}${PROMPT}`, "the project page again");
    await session.run(
      `const select = document.querySelector("[data-testid='run-on'] select");
       select.value = [...select.options].find((o) => o.textContent.startsWith("devbox")).value;
       select.dispatchEvent(new Event("change", { bubbles: true }));`,
    );
    await session.waitUntil(
      `return [...document.querySelectorAll("form[aria-label='New session'] select option")]
         .some((o) => o.textContent.startsWith("Mock"));`,
      "the other computer's agents",
    );
    await pickAgent();
    await session.type(await session.waitFor(`${START}${PROMPT}`), `Then there${Keys.enter}`);
    await session.waitFor(
      sessionLink("webapp", "Then there"),
      "the session on the other computer",
      60_000,
    );
    await session.waitFor(SESSION_PROMPT, "the other computer's session open");
    const farClone = join(farHome, "code", "webapp");
    if (!existsSync(join(farClone, "README.md"))) {
      throw new Error("the repository was not cloned on the other computer");
    }
    const bars = await session.run<string[]>(
      `return [...document.querySelectorAll("[data-project-section]")]
         .map((e) => e.getAttribute("aria-label"));`,
    );
    if (JSON.stringify(bars) !== JSON.stringify(["webapp"])) {
      throw new Error(`the sidebar has ${JSON.stringify(bars)}, not one bar for the repository`);
    }
    await session.waitFor(sessionLink("webapp", "First here"), "both sessions under the one bar");
    // The app says where each is: the session on the other computer names it, in the bar and
    // under its own tabs; the one on this computer names none in the bar.
    await session.waitUntil(
      `const row = (title) =>
         [...document.querySelectorAll("[data-testid='sidebar'] a[data-session-id]")]
           .find((a) => a.textContent.includes(title));
       const computer = (el) =>
         el?.querySelector("[data-testid='session-computer']")?.textContent.trim() ?? null;
       return computer(row("Then there")) === "on devbox"
         && computer(row("First here")) === null
         && computer(document.querySelector("[data-testid='session-view']")) === "· on devbox";`,
      "the session on the other computer naming it, in the bar and in its header",
    );
    await shot("4-one-bar");
    done(
      "choosing the other computer clones the repository there and starts the session; both checkouts are one bar, and the session there says where it is",
    );

    // --- Push, on the other computer --------------------------------------------------------
    writeFileSync(join(farClone, "notes.txt"), "made on the other computer\n");
    await session.type(await session.waitFor(SESSION_PROMPT), `Second turn${Keys.enter}`);
    await click(text("Changes", "button"), "the Changes tab");
    await session.waitFor(
      `${PUSH}[normalize-space()='Commit 1 file and push'][not(@disabled)]`,
      "the button saying what it will do",
      30_000,
    );
    await shot("5-push");
    await click(PUSH);
    // The button pushes nothing by itself: a dialog lists the file and takes the message.
    const message = await session.waitFor(
      inDialog("Push", "//textarea"),
      "the commit message in the Push dialog",
    );
    await session.waitFor(
      inDialog("Push", "//li[contains(normalize-space(), 'notes.txt')]"),
      "the file to commit, listed",
    );
    await session.waitUntil(
      `const el = document.activeElement;
       return el !== null && el.tagName === "TEXTAREA" && el.value === "Then there"
         && el.selectionStart === 0 && el.selectionEnd === el.value.length;`,
      "the session's title offered as the message, selected",
    );
    if (commits(bare) !== 1) {
      throw new Error("something was pushed before the dialog was answered");
    }
    await shot("5-push-dialog");
    // Typing replaces the title; Enter pushes.
    await session.type(message, `Notes from the other computer${Keys.enter}`);
    await session.waitFor(`${PUSH}[normalize-space()='Pushed'][@disabled]`, "Pushed", 30_000);
    await session.waitUntil(
      `return document.querySelector("[role='dialog']") === null;`,
      "the dialog closed once it was pushed",
    );
    if (commits(bare) !== 2) throw new Error(`the remote has ${commits(bare)} commits, not 2`);
    if (subject(bare) !== "Notes from the other computer") {
      throw new Error(`the commit is named "${subject(bare)}", not as it was written`);
    }
    done(
      "Push opens a dialog that lists what will be committed, takes the message, and pushes from the other computer",
    );

    await click("//button[@aria-label='More push actions']");
    await click("//*[@role='menu']//*[normalize-space()='Push after every turn']");
    await session.waitUntil(
      `return localStorage.getItem("agentcode.web.autoPush") === "true";`,
      "the choice remembered for new sessions",
    );
    writeFileSync(join(farClone, "more.txt"), "after the next turn\n");
    await click(text("Conversation", "button"), "the conversation tab");
    await session.type(await session.waitFor(SESSION_PROMPT), `Third turn${Keys.enter}`);
    await until("the push after the turn", () => commits(bare) === 3, 30_000);
    done("Push after every turn pushes when a turn ends, without a click");

    // --- The other computer lost, and back --------------------------------------------------
    writeFileSync(downFlag, "");
    const pid = Number(readFileSync(sshPid, "utf8").trim());
    try {
      process.kill(-pid, "SIGKILL");
    } catch {
      process.kill(pid, "SIGKILL");
    }
    const there = sessionLink("webapp", "Then there");
    await session.waitFor(
      `${there}[@data-unreachable]`,
      "the session marked not reachable",
      30_000,
    );
    await session.waitFor(
      "//*[@data-testid='session-unreachable'][contains(., 'devbox is not connected')]",
      "the open session saying its computer is not connected",
    );
    await shot("6-not-connected");
    await session.waitFor(
      sessionLink("webapp", "First here"),
      "this computer's session still there",
    );
    done("a lost computer's session stays listed, dimmed, and says devbox is not connected");

    rmSync(downFlag);
    await go("#/settings/computers");
    await session.waitFor(computer("devbox"), "devbox in Settings > Computers");
    // It tries again by itself; "Try again" is there while it waits.
    for (const end = Date.now() + 60_000; ; ) {
      if ((await session.find(`${computer("devbox")}[@data-status='connected']`)) !== null) break;
      const again = await session.find(`${computer("devbox")}${text("Try again", "button")}`);
      if (again !== null) await session.click(again).catch(() => undefined);
      if (Date.now() > end) throw new Error("devbox did not come back");
      await sleep(500);
    }
    await session.waitGone(`${there}[@data-unreachable]`, "the session reachable again", 30_000);
    await click(there);
    await session.waitFor(SESSION_PROMPT, "the session open again");
    await session.waitUntil(
      `return document.querySelector("[data-testid='session-unreachable']") === null
         && document.querySelector('[data-slot="timeline"]')?.textContent.includes("Third turn");`,
      "the conversation back by itself",
    );
    done("when the computer is back the session is reachable and shows its conversation");

    // --- A new project from a name, with a GitHub repository --------------------------------
    await click(text("Add project", "button"));
    await session.type(await session.waitFor(NEW_PROJECT, "the new-project field"), "fresh-app");
    await session.waitFor(`${NEW_PROJECT}[@data-kind='name']`, "the field reading a name");
    // Nothing is made on GitHub until the box is checked.
    const CREATE_REPO = "//input[@data-testid='new-project-create-repo']";
    await session.waitFor(CREATE_REPO, "the Create GitHub repository box, where gh is there");
    await session.waitUntil(
      `return document.querySelector("[data-testid='new-project-create-repo']").checked === false;`,
      "the box unchecked at first",
    );
    await click(CREATE_REPO);
    await click(inDialog("New project", text("Options", "button")));
    await session.waitUntil(
      `const selects = [...document.querySelectorAll("[data-testid='new-project-options'] select")];
       const texts = (x) => [...x.options].map((o) => o.textContent);
       return document.querySelector("[data-testid='new-project-create-repo']").checked
         && selects.some((x) => texts(x).join() === "Private,Public" && x.value === "private")
         && selects.some((x) => texts(x).includes("devbox"));`,
      "the box checked, private chosen, and the computer offered",
    );
    await shot("7-new-project");
    await click(inDialog("New project", text("Create project", "button")));
    await session.waitFor(section("fresh-app"), "fresh-app in the sidebar", 60_000);
    const fresh = join(home, "code", "fresh-app");
    if (!existsSync(join(fresh, ".git"))) throw new Error("~/code/fresh-app is not a repository");
    if (commits(join(hosted, "fresh-app.git")) !== 1) {
      throw new Error("the new repository did not get the first commit");
    }
    const asked = readFileSync(ghLog, "utf8");
    if (!/^repo create fresh-app --private /m.test(asked)) {
      throw new Error(`gh was asked: ${asked}`);
    }
    done("a name makes ~/code/fresh-app with a private GitHub repository behind it (through gh)");

    const left = readdirSync(join(home, "code")).sort();
    if (JSON.stringify(left) !== JSON.stringify(["fresh-app", "webapp"])) {
      throw new Error(`~/code holds ${JSON.stringify(left)}`);
    }
  } catch (error) {
    failed += 1;
    console.error(`  FAILED: ${error instanceof Error ? error.message : String(error)}`);
    if (s !== null) {
      try {
        const file = join(out, "failure.png");
        execFileSync("import", ["-window", "root", file], { env: sb.env });
        console.error(`    screenshot ${file}`);
        console.error((await s.bodyText()).slice(0, 1500));
      } catch {
        // The screenshot is a help, not a result.
      }
    }
  } finally {
    await s?.end().catch(() => undefined);
    near?.kill();
    far?.kill();
    await sb.stop();
  }
  if (failed > 0) {
    console.error("machines: FAILED");
    process.exitCode = 1;
  } else {
    console.log(`machines: all ${step} steps passed`);
  }
}

await main();
