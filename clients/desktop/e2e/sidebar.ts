// The sidebar's folders and menus, the automatic session titles and the directory field, in a
// browser against a real server: what the unit tests of those parts only see through fakes.
// The browser is WebKit's MiniBrowser (the engine the desktop app uses), driven through
// WebKitWebDriver on a virtual display, in the walk's sandbox, against
// `agentcode serve --listen 127.0.0.1:<port> --web <clients/web/dist>` with the mock agent.
//
//   node e2e/sidebar.ts            (needs clients/web/dist: pnpm --filter @agentcode/web build)
//
// Environment: AGENTCODE_BIN_DIR (the directory holding `agentcode`), AGENTCODE_E2E_OUT
// (screenshots; default e2e/output/sidebar), MINIBROWSER (default
// /usr/lib/webkit2gtk-4.1/MiniBrowser).

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { makeProject } from "./project.ts";
import { FOCUS_IN_PROMPT, PROMPT, PROMPT_TEXT, SESSION_PROMPT } from "./prompt.ts";
import { type Sandbox, startSandbox } from "./sandbox.ts";
import { scriptPrompt } from "./scripts.ts";
import {
  CONNECTED_SERVER,
  type Element,
  Keys,
  Session,
  WebDriverError,
  xpathLiteral,
} from "./webdriver.ts";

const here = new URL(".", import.meta.url).pathname;
const webDist = resolve(here, "../../web/dist");
const binDir = process.env.AGENTCODE_BIN_DIR;
const out = resolve(process.env.AGENTCODE_E2E_OUT ?? join(here, "output", "sidebar"));
const browser = process.env.MINIBROWSER ?? "/usr/lib/webkit2gtk-4.1/MiniBrowser";

/** WebDriver's code points for the keys `Keys` does not name. */
const TAB = "";
const DOWN = "";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const text = (t: string, tag = "*") => `//${tag}[normalize-space()=${xpathLiteral(t)}]`;
const inDialog = (title: string, rest: string) =>
  `//*[@role='dialog'][.//*[normalize-space()=${xpathLiteral(title)}]]${rest}`;
const section = (project: string) => `//section[@aria-label=${xpathLiteral(project)}]`;
const sessionLink = (project: string, title: string) =>
  `${section(project)}//a[@data-session-id][contains(normalize-space(), ${xpathLiteral(title)})]`;
const labelled = (label: string) => `//button[@aria-label=${xpathLiteral(label)}]`;
const menuItem = (label: string) =>
  `//*[@role='menu']//*[@role='menuitem'][normalize-space()=${xpathLiteral(label)}]`;
const option = (name: string) =>
  `//*[@role='listbox']//*[@role='option'][contains(normalize-space(), ${xpathLiteral(name)})]`;
const PATH_FIELD = inDialog("New project", "//input[@role='combobox']");

const ORDER = `return [...document.querySelectorAll("[data-project-section]")]
  .map((e) => e.getAttribute("aria-label"));`;
const FIELD_VALUE = `return document.querySelector("[role=dialog] input[role=combobox]")?.value;`;

/** The session's title a script prompt gives through the mock agent's `session_title` step. */
const namedByAgent = {
  steps: [
    { op: "session_title", title: '"Named by the agent."' },
    { op: "message", text: "ok" },
  ],
};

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

async function main(): Promise<void> {
  if (!existsSync(join(webDist, "index.html"))) {
    console.error(`sidebar: no ${webDist}; run pnpm --filter @agentcode/web build`);
    process.exitCode = 2;
    return;
  }
  const sb: Sandbox = await startSandbox({
    pathPrepend: binDir !== undefined ? [binDir] : [],
    out,
  });
  let server: ChildProcess | null = null;
  let s: Session | null = null;
  let failed = 0;
  let unverified = 0;
  let step = 0;
  let hoverNoted = false;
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
    console.log(`sidebar: server ${url}, display ${sb.display}, output ${out}`);
    s = await Session.start(sb.driver, browser, ["--automation"]);
    const session = s;
    const shot = async (name: string) => {
      await sleep(400);
      const file = join(out, `${name}.png`);
      execFileSync("import", ["-window", "root", file], { env: sb.env });
      console.log(`    screenshot ${file}`);
    };
    /** Clicks what `xpath` finds; the page may redraw it between finding and clicking. */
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
    const order = (want: readonly string[], what: string) =>
      session.waitUntil(
        `${ORDER.replace("return ", "const got = ")}
         return JSON.stringify(got) === ${JSON.stringify(JSON.stringify(want))};`,
        what,
      );
    const connected = () => session.waitFor(CONNECTED_SERVER, "connected", 30_000);
    const raw = session as unknown as {
      call(method: string, path: string, body?: unknown): Promise<unknown>;
    };
    const pointer = (actions: readonly object[]) =>
      raw.call("POST", "/actions", {
        actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions }],
      });
    const move = (x: number, y: number) => ({ type: "pointerMove", duration: 120, x, y });
    const centre = (xpath: string) =>
      session.run<{ x: number; y: number }>(
        `const el = document.evaluate(arguments[0], document, null, 9, null).singleNodeValue;
         el.scrollIntoView({ block: "nearest" });
         const r = el.getBoundingClientRect();
         return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) };`,
        xpath,
      );
    /** Opens a session row's menu: the button shows while the row is hovered or focused. */
    const rowMenu = async (title: string) => {
      const button = labelled(`More actions for ${title}`);
      const at = await centre(sessionLink("alpha-proj", title));
      await pointer([move(at.x, at.y)]);
      await sleep(300);
      if ((await session.find(button)) === null) {
        // The driver's pointer did not count as hovering: reach the button as the keyboard does.
        if (!hoverNoted) {
          hoverNoted = true;
          unverified += 1;
          console.log("    NOT VERIFIED: the row's menu button showing on hover");
        }
        await session.run(
          "document.evaluate(arguments[0], document, null, 9, null).singleNodeValue.focus();",
          button,
        );
      }
      await click(button);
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
      "sidebar",
    ]);
    await click(text("Change token", "button"));
    const token = await session.waitFor("//*[@role='dialog']//input[@type='password']", "token");
    await session.type(token, readFileSync(tokenFile, "utf8").trim());
    await click(`//*[@role='dialog']${text("Connect", "button")}`);
    await connected();

    // Three directories in the sandbox's home: a git repository, a plain directory, and the
    // walk's project.
    const home = sb.env.HOME ?? "";
    mkdirSync(join(home, "alpha-proj"));
    execFileSync("git", ["init", "-q"], { cwd: join(home, "alpha-proj"), env: sb.env });
    mkdirSync(join(home, "beta-proj", "inner"), { recursive: true });
    const walkRoot = makeProject(home, sb.env);

    // --- The directory field -------------------------------------------------------------
    await click(text("Add project", "button"));
    let field: Element = await session.waitFor(PATH_FIELD, "the path field");
    // The one field takes a name, a repository or a path: a path is what gets suggestions.
    await session.type(field, "~/");
    const alpha = await session.textOf(option("alpha-proj/"), "the home directory's suggestions");
    await session.waitFor(option("beta-proj/"), "beta-proj suggested");
    if (!/\bgit\b/.test(alpha)) throw new Error(`alpha-proj is not marked git: ${alpha}`);
    const beta = await session.textOf(option("beta-proj/"));
    if (/\bgit\b/.test(beta)) throw new Error(`beta-proj is marked git: ${beta}`);
    await shot("1-suggestions");
    done("~/ suggests the home directory's directories; a repository is marked");

    await session.type(field, Keys.escape);
    await session.waitGone("//*[@role='listbox']", "the list closed by Escape");
    await session.waitFor(PATH_FIELD, "the dialog still open after Escape");
    done("Escape closes the list and leaves the dialog open");

    await session.type(field, "al");
    await session.waitUntil(
      `return document.querySelectorAll("[role=listbox] [role=option]").length === 1;`,
      "one suggestion for ~/al",
    );
    await session.type(field, TAB);
    await session.waitUntil(
      `${FIELD_VALUE.replace("return ", "const v = ")}
       return v === "~/alpha-proj/" && document.activeElement?.getAttribute("role") === "combobox";`,
      "Tab completing ~/al to ~/alpha-proj/ with the focus kept",
    );
    done("Tab completes the only suggestion and keeps the focus in the field");

    await session.type(field, Keys.enter);
    await session.waitFor(section("alpha-proj"), "alpha-proj in the sidebar after Enter");
    done("Enter in the field adds the project (~/ is understood by the server)");

    await click(text("Add project", "button"));
    field = await session.waitFor(PATH_FIELD, "the path field again");
    await session.type(field, "~/");
    const again = await session.textOf(option("alpha-proj/"), "the suggestions again");
    if (!again.includes("already a project")) {
      throw new Error(`alpha-proj is not marked as a project: ${again}`);
    }
    await shot("2-already-a-project");
    await session.type(field, "be");
    await session.waitUntil(
      `return document.querySelectorAll("[role=listbox] [role=option]").length === 1;`,
      "one suggestion for ~/be",
    );
    await session.type(field, DOWN);
    await session.type(field, Keys.enter);
    await session.waitUntil(
      `${FIELD_VALUE.replace("return ", "const v = ")} return v === "~/beta-proj/";`,
      "Enter taking the chosen suggestion",
    );
    await session.waitFor(option("inner/"), "the next level suggested at once");
    await click(inDialog("New project", text("Add project", "button")));
    await session.waitFor(section("beta-proj"), "beta-proj in the sidebar");
    done("Down and Enter take a suggestion, the next level is suggested, the button adds it");

    await click(text("Add project", "button"));
    field = await session.waitFor(PATH_FIELD, "the path field a third time");
    await session.type(field, walkRoot);
    await click(inDialog("New project", text("Add project", "button")));
    await session.waitFor(section("walk-project"), "walk-project in the sidebar");
    await order(["alpha-proj", "beta-proj", "walk-project"], "the projects by name");
    done("a full path typed and the button still add a project; projects are listed by name");

    // --- Session titles ------------------------------------------------------------------
    const startSession = async () => {
      await click(text("New session", "button"));
      // The project chooser is the platform's own list; choose as picking a line there does.
      await session.waitFor("//*[@role='dialog']//select", "the project chooser");
      await session.run(
        `const select = document.querySelector("[role=dialog] select");
         const line = [...select.options].find((o) => o.textContent.startsWith(arguments[0] + " ("));
         select.value = line.value;
         select.dispatchEvent(new Event("change", { bubbles: true }));`,
        "alpha-proj",
      );
      await click("//*[@role='dialog']//label[contains(normalize-space(), 'Mock')]");
      // The project's page behind the dialog has a "Start session" of its own.
      await click(`//*[@role='dialog']${text("Start session", "button")}`);
      return session.waitFor(SESSION_PROMPT, "the session's prompt box");
    };
    // The mock agent is checked (the walk's server checks none at start), so the server
    // knows its models before a session exists.
    await session.run(`location.hash = "#/settings/agents";`);
    const mockCard = "//li[@aria-label='Mock']";
    await click(`${mockCard}${text("Check again", "button")}`);
    await session.waitFor(
      `${mockCard}//*[@data-availability='available']`,
      "the mock agent checked",
    );

    // The first session from the project's own page. A click anywhere on the project's bar
    // in the sidebar opens it (here on the bar's empty part, beside the menu, not on the
    // name): a prompt box, already focused; a prompt and Enter start the session and send
    // the prompt.
    const spot = await session.run<{ x: number; y: number; on: string }>(
      `const bar = document.evaluate(arguments[0], document, null, 9, null).singleNodeValue;
       bar.scrollIntoView({ block: "nearest" });
       const r = bar.getBoundingClientRect();
       const menu = bar.querySelector("[data-project-menu]").getBoundingClientRect();
       const x = Math.round(menu.left - 16);
       const y = Math.round(r.top + r.height / 2);
       const on = document.elementFromPoint(x, y);
       const control = on?.closest("a, button") ?? null;
       return { x, y, on: on === null ? "nothing" : control !== null ? "a control" : on.tagName };`,
      `${section("alpha-proj")}//*[@data-testid='project-heading']`,
    );
    if (spot.on === "nothing" || spot.on === "a control") {
      throw new Error(`the bar's empty part is ${spot.on}`);
    }
    await session.clickAt(spot.x, spot.y);
    const START = "//form[@aria-label='New session']";
    await session.waitFor(`${START}${PROMPT}`, "the project page's prompt box");
    await session.waitUntil(
      `return document.activeElement?.closest("form")?.getAttribute("aria-label") === "New session"
         && ${FOCUS_IN_PROMPT};`,
      "the focus in the project page's prompt box",
    );
    await session.run(
      `const select = document.querySelector("form[aria-label='New session'] select");
       const line = [...select.options].find((o) => o.textContent.startsWith("Mock"));
       select.value = line.value;
       select.dispatchEvent(new Event("change", { bubbles: true }));`,
    );
    // The model and effort the session starts on are chosen beside the agent: the agent's
    // default model is shown, another is picked, and the efforts are that model's.
    const pick = (kind: string, label: string) =>
      session.run(
        `const select = document.querySelector(
           "form[aria-label='New session'] [data-start-picker='" + arguments[0] + "'] select");
         const line = [...select.options].find((o) => o.textContent === arguments[1]);
         select.value = line.value;
         select.dispatchEvent(new Event("change", { bubbles: true }));`,
        kind,
        label,
      );
    const picked = (kind: string) =>
      `document.querySelector("form[aria-label='New session'] [data-start-picker='${kind}'] select")
         ?.selectedOptions[0]?.textContent`;
    await session.waitUntil(
      `return ${picked("model")} === "Mock Small";`,
      "the mock agent's default model shown",
    );
    await pick("model", "Mock Large");
    await pick("effort", "High");
    await session.waitUntil(
      `return ${picked("model")} === "Mock Large" && ${picked("effort")} === "High";`,
      "the model and effort picked",
    );
    await shot("3-project-page");
    await session.type(
      await session.waitFor(`${START}${PROMPT}`),
      `Fix the flaky login test${Keys.enter}`,
    );
    await session.waitFor(
      sessionLink("alpha-proj", "Fix the flaky login test"),
      "the session started from the project's page, named by its first prompt",
    );
    // The session opened, its first turn ran on the mock agent, and its prompt box is empty.
    await session.waitUntil(
      `return location.hash.startsWith("#/s/")
         && (${PROMPT_TEXT})(document.querySelector("[data-keys-prompt][role=combobox]")) === ""
         && document.querySelector('[data-slot="timeline"]')?.textContent.includes("Fix the flaky login test");`,
      "the session open with its first prompt sent",
    );
    // The session runs on what was picked: its own pickers show it.
    const inSession = (key: string) =>
      `document.querySelector("[data-picker='${key}'] select")?.selectedOptions[0]?.textContent`;
    await session.waitUntil(
      `return ${inSession("model")} === "Mock Large" && ${inSession("effort")} === "High";`,
      "the session on the model and effort picked",
    );
    done("a project's page starts a session from a prompt, on the model and effort picked");

    // Back on the project's page the agent last used there is offered first, with the model
    // and effort it was started on.
    await click(`${section("alpha-proj")}//h3//a`);
    await session.waitFor(`${START}${PROMPT}`, "the project page again");
    await session.waitUntil(
      `const select = document.querySelector("form[aria-label='New session'] select");
       return select?.selectedOptions[0]?.textContent.startsWith("Mock")
         && ${picked("model")} === "Mock Large" && ${picked("effort")} === "High";`,
      "the agent last used in the project chosen, with its model and effort",
    );
    done("the project's page offers the agent, model and effort last used");

    const box = await startSession();
    await session.type(box, scriptPrompt(namedByAgent) + Keys.enter);
    await session.waitFor(
      sessionLink("alpha-proj", "Named by the agent"),
      "the session named by the agent",
    );
    const named = await session.textOf(sessionLink("alpha-proj", "Named by the agent"));
    if (named.includes('"') || named.includes("agent.")) {
      throw new Error(`the agent's title was not tidied: ${named}`);
    }
    await shot("4-titles");
    done("the agent's title replaces it, without its quotes and full stop");

    // --- The sidebar's place and its projects' bars ---------------------------------------
    // The sidebar is to the right of the main area; a project's name is drawn larger than a
    // session's title, in a bar tall enough to click; the bar of the project whose page shows
    // is marked.
    const look = await session.run<{
      sidebar: number;
      main: number;
      name: number;
      title: number;
      bar: number;
    }>(
      `const px = (el) => parseFloat(getComputedStyle(el).fontSize);
       const bar = document.querySelector("section[aria-label='alpha-proj'] [data-testid=project-heading]");
       const link = document.querySelector("section[aria-label='alpha-proj'] a[data-session-id]");
       return {
         sidebar: document.querySelector("[data-testid=sidebar]").getBoundingClientRect().left,
         main: document.querySelector("main").getBoundingClientRect().right,
         name: px(bar.querySelector("h3 a")),
         title: px(link),
         bar: bar.getBoundingClientRect().height,
       };`,
    );
    if (look.sidebar < look.main - 1) {
      throw new Error(
        `the sidebar starts at ${look.sidebar}px, the main area ends at ${look.main}px`,
      );
    }
    if (!(look.name > look.title)) {
      throw new Error(`a project's name is ${look.name}px, a session's title ${look.title}px`);
    }
    if (look.bar < 32) throw new Error(`a project's bar is ${look.bar}px tall`);
    done(
      `the sidebar is on the right; a project's name (${look.name}px) is larger than a session's title (${look.title}px), its bar ${look.bar}px tall`,
    );

    // --- Folders -------------------------------------------------------------------------
    const fold = labelled("Sessions in alpha-proj");
    await click(fold);
    await session.waitFor(`${fold}[@aria-expanded='false']`, "alpha-proj collapsed");
    await session.waitGone(sessionLink("alpha-proj", "Named by the agent"), "its sessions hidden");
    const count = await session.textOf(`${section("alpha-proj")}//*[@data-testid='session-count']`);
    if (!count.includes("2")) throw new Error(`a collapsed project shows "${count}", not 2`);
    await shot("5-collapsed");
    await session.run("location.reload()");
    await session.waitFor(
      `${fold}[@aria-expanded='false']`,
      "still collapsed after a reload",
      30_000,
    );
    await click(fold);
    await session.waitFor(sessionLink("alpha-proj", "Named by the agent"), "its sessions back");
    done("a project collapses, shows its count, and stays collapsed over a reload");

    // --- Arranging -----------------------------------------------------------------------
    await click(`${section("alpha-proj")}${labelled("More actions for alpha-proj")}`);
    await session.waitFor(menuItem("Move down"), "the project's menu");
    await shot("6-project-menu");
    await click(menuItem("Move down"));
    await order(["beta-proj", "alpha-proj", "walk-project"], "alpha-proj moved down");
    await session.run("location.reload()");
    await session.waitFor(section("walk-project"), "the sidebar after a reload", 30_000);
    await order(["beta-proj", "alpha-proj", "walk-project"], "the order kept by the server");
    done("Move down reorders, and the order survives a reload (it is the server's)");

    // --- Sessions: rename, archive, unarchive --------------------------------------------
    await rowMenu("Fix the flaky login test");
    await click(menuItem("Rename…"));
    const title = await session.waitFor(inDialog("Rename session", "//input"), "the title field");
    await session.clear(title);
    await session.type(title, `Login flake${Keys.enter}`);
    await session.waitFor(sessionLink("alpha-proj", "Login flake"), "the renamed session");
    done("a session is renamed from its menu");

    await rowMenu("Login flake");
    await click(menuItem("Archive"));
    await session.waitGone(sessionLink("alpha-proj", "Login flake"), "the archived session gone");
    // The project's settings, from its menu: trust, archiving and the archived sessions.
    await click(`${section("alpha-proj")}${labelled("More actions for alpha-proj")}`);
    await click(menuItem("Project settings"));
    await session.waitFor(labelled("Unarchive Login flake"), "the project's archived sessions");
    await session.waitFor(text("Archive project", "button"), "archiving in the project's settings");
    await shot("7-project-settings");
    await click(labelled("Unarchive Login flake"));
    await session.waitFor(sessionLink("alpha-proj", "Login flake"), "the session back");
    done("a session is archived from its menu and unarchived in its project's settings");

    // --- Projects: archive, unarchive ----------------------------------------------------
    await click(`${section("beta-proj")}${labelled("More actions for beta-proj")}`);
    await click(menuItem("Archive project"));
    await session.waitGone(section("beta-proj"), "the archived project gone");
    await session.run("location.hash = '#/settings/projects'");
    const archived = "//section[@aria-label='Archived projects']";
    await session.waitFor(
      `${archived}//*[contains(normalize-space(), 'beta-proj')]`,
      "it in Settings",
    );
    await shot("8-settings-projects");
    await click(`${archived}//button[normalize-space()='Unarchive']`);
    await session.waitFor(section("beta-proj"), "the project back in the sidebar");
    done("a project is archived from its menu and unarchived in Settings > Projects");

    // --- Dragging a heading --------------------------------------------------------------
    // With the display's own pointer (e2e/drag.py): the driver's pointer starts a drag that it
    // cannot drop. Page coordinates become screen coordinates by the window's place and the
    // height of the browser's toolbar.
    const origin = await session.run<{ x: number; y: number }>(
      `return {
         x: window.screenX + Math.round((window.outerWidth - window.innerWidth) / 2),
         y: window.screenY + (window.outerHeight - window.innerHeight),
       };`,
    );
    const from = await centre(`${section("walk-project")}//h3`);
    const to = await centre(`${section("beta-proj")}//h3`);
    const before = await session.run<string[]>(ORDER);
    execFileSync(
      "python3",
      [
        join(here, "drag.py"),
        sb.display,
        ...[from.x + origin.x, from.y + origin.y],
        ...[from.x + origin.x, from.y + origin.y - 10],
        ...[to.x + origin.x, to.y + origin.y + 4],
        ...[to.x + origin.x, to.y + origin.y - 8],
      ].map(String),
      { env: sb.env, stdio: "inherit" },
    );
    try {
      await session.waitUntil(
        `${ORDER.replace("return ", "const got = ")} return got[0] === "walk-project";`,
        "walk-project dragged to the top",
        5000,
      );
      await shot("9-dragged");
      await session.run("location.reload()");
      await session.waitFor(section("walk-project"), "the sidebar after a reload", 30_000);
      await order(["walk-project", ...before.filter((p) => p !== "walk-project")], "kept");
      done("dragging a heading above the first project reorders, and the server keeps it");
    } catch (error) {
      await shot("9-drag-failed");
      throw new Error(
        `dragging a heading: ${error instanceof Error ? error.message : error} (window origin ${JSON.stringify(origin)}, from ${JSON.stringify(from)}, to ${JSON.stringify(to)})`,
      );
    }

    // --- The same on a phone -------------------------------------------------------------
    await session.setWindowSize(390, 844);
    await sleep(500);
    await click(labelled("Open sidebar"));
    const drawerMenu = `${section("alpha-proj")}${labelled("More actions for alpha-proj")}`;
    await session.waitFor(drawerMenu, "the drawer's project menus");
    await shot("10-phone-drawer");
    await click(drawerMenu);
    await session.waitFor(menuItem("Archive project"), "the menu in the drawer");
    await shot("11-phone-menu");
    await session.type(await session.waitFor(menuItem("Archive project")), Keys.escape);
    await click(text("Add project", "button"));
    field = await session.waitFor(PATH_FIELD, "the path field on a phone");
    await session.type(field, "~/");
    await session.waitFor(option("beta-proj/"), "suggestions on a phone");
    const fits = await session.run<{ over: number; list: number; height: number }>(
      `const list = document.querySelector("[role=listbox]").getBoundingClientRect();
       return {
         over: document.documentElement.scrollWidth - document.documentElement.clientWidth,
         list: Math.round(list.bottom),
         height: window.innerHeight,
       };`,
    );
    await shot("12-phone-suggestions");
    if (fits.over > 0) throw new Error(`the page is ${fits.over}px wider than the phone`);
    if (fits.list > fits.height) {
      throw new Error(`the suggestions end at ${fits.list}px of ${fits.height}px`);
    }
    done("on a phone: the drawer's menus open, and the suggestions fit the screen");
  } catch (error) {
    failed += 1;
    console.error(`  FAILED: ${error instanceof Error ? error.message : String(error)}`);
    if (error instanceof Error && error.stack !== undefined) {
      console.error(error.stack.split("\n").slice(1, 5).join("\n"));
    }
    try {
      execFileSync("import", ["-window", "root", join(out, "failure.png")], { env: sb.env });
      console.error(`    screenshot ${join(out, "failure.png")}`);
    } catch {
      // No picture; the text below still says where it stopped.
    }
    console.error(await s?.bodyText().catch(() => ""));
  } finally {
    await s?.end().catch(() => {});
    server?.kill("SIGTERM");
    await sb.stop();
  }
  const note = unverified > 0 ? ` (${unverified} not verified)` : "";
  console.log(failed === 0 ? `sidebar: all ${step} steps passed${note}` : "sidebar: FAILED");
  process.exitCode = failed === 0 ? 0 : 1;
}

if (process.argv[1] === new URL(import.meta.url).pathname) await main();
