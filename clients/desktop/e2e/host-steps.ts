// Steps of the walk about what the shell takes over from the web app: links in agent output
// (opened by the stand-in `xdg-open`, after showing the address when it must), the wording
// about where tokens are, a WebSocket server reached only through the shell (the page's own
// WebSocket refused by the content security policy), the data directory's mode, and the
// environment of the server the app started.

import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { readFileSync, statSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { type Sandbox, SHELL_MARK, serverEnvironments } from "./sandbox.ts";
import { scriptPrompt } from "./scripts.ts";
import { type Session, xpathLiteral } from "./webdriver.ts";

/** What the walk gives these steps. */
export interface Walk {
  readonly s: () => Session;
  readonly sb: () => Sandbox;
  click(xpath: string, what?: string): Promise<void>;
  shot(name: string): Promise<void>;
  prompt(body: string): Promise<void>;
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const text = (t: string, tag = "*") => `//${tag}[normalize-space()=${xpathLiteral(t)}]`;
const containing = (t: string, tag = "*") =>
  `//${tag}[contains(normalize-space(), ${xpathLiteral(t)})]`;
const inDialog = (title: string, rest: string) =>
  `//*[@role='dialog'][.//*[normalize-space()=${xpathLiteral(title)}]]${rest}`;

function check(ok: unknown, what: string): void {
  if (!ok) throw new Error(`check failed: ${what}`);
}

/** Port 9 on loopback: nothing is reached even if something did open it. */
const PLAIN = "http://127.0.0.1:9/plain";
const DOCS = "http://127.0.0.1:9/docs";
/** A host with a Cyrillic "а" in place of the Latin "a". */
const LOOKALIKE = "https://аpple.example/login";
const LOOKALIKE_SHOWN = "https://xn--pple-43d.example/login";

export const LINKS_TEXT = [
  "Links check:",
  `<${PLAIN}>`,
  `[the docs](${DOCS})`,
  `[${"https://apple.example/login"}](${LOOKALIKE})`,
  "[a file](file:///etc/passwd)",
].join(" ");

function opened(sb: Sandbox): string[] {
  return readFileSync(sb.openedLog, "utf8").split("\n").filter(Boolean);
}

/** The data directory is private from the first launch on. */
export async function dataDirIsPrivate(w: Walk): Promise<void> {
  const env = w.sb().env;
  const dir = join(env.XDG_DATA_HOME ?? "", "dev.agentcode.desktop");
  const mode = statSync(dir).mode & 0o777;
  check(mode === 0o700, `${dir} is 0700 (it is ${mode.toString(8)})`);
}

/**
 * The server the app started has the login shell's environment, not only the app's own: an
 * app started from a launcher has a bare PATH, and a server started with that would not
 * find the agents a terminal finds.
 */
export async function serverHasTheShellsEnvironment(w: Walk): Promise<void> {
  const servers = serverEnvironments(w.sb().root);
  check(servers.length === 1, `one server was started (${servers.length})`);
  const env = servers[0] ?? [];
  check(env.includes(SHELL_MARK), "it has what the login shell's startup file set");
  check(env.includes("AGENTCODE_MOCK_DRIVER=1"), "and what the app itself was started with");
  check(
    !env.some((v) => v.startsWith("AGENTCODE_RESOLVING_ENVIRONMENT=")),
    "but not the mark the shell was asked with",
  );
}

/** Links in agent output: opened by the shell, the address shown first when it must be. */
export async function linksOpenInTheBrowser(w: Walk): Promise<void> {
  const s = w.s();
  const sb = w.sb();
  await w.prompt(scriptPrompt({ steps: [{ op: "message", text: LINKS_TEXT }] }));
  await s.waitFor(`//a[@href=${xpathLiteral(DOCS)}]`, "the links in the reply");
  const origin = await s.run<string>("return location.origin");
  // A link whose text is its address opens at once.
  await w.click(`//a[normalize-space()=${xpathLiteral(PLAIN)}]`, "the plain link");
  for (let i = 0; i < 50 && opened(sb).length === 0; i++) await sleep(100);
  check(opened(sb).join() === PLAIN, `the plain link was opened (${opened(sb).join()})`);
  check((await s.find("//*[@data-desktop-link-dialog]")) === null, "no dialog for it");
  // A link whose text is something else: its address is shown, and Cancel opens nothing.
  await w.click(text("the docs", "a"), "the docs link");
  const dialog = "//*[@data-desktop-link-dialog='confirm']";
  const shown = await s.textOf(`${dialog}//*[@data-link-address]`, "the address");
  check(shown === DOCS, `the full address is shown (${shown})`);
  await w.shot("link-confirm-text");
  await w.click(`${dialog}${text("Cancel", "button")}`);
  await s.waitGone(dialog);
  check(opened(sb).length === 1, "Cancel opened nothing");
  // A look-alike host: shown in punycode, and that is what is opened.
  await w.click(`//a[contains(@href, 'xn--pple-43d')]`, "the look-alike link");
  const idn = await s.textOf(`${dialog}//*[@data-link-address]`, "the address");
  check(idn === LOOKALIKE_SHOWN, `the punycode form is shown (${idn})`);
  check((await s.textOf(dialog)).includes("outside plain ASCII"), "the reason is given");
  await w.shot("link-confirm-punycode");
  // Open is disabled for a moment after the dialog appears (no double click through it).
  await s.waitFor(`${dialog}//button[normalize-space()='Open' and not(@disabled)]`, "Open armed");
  await w.click(`${dialog}${text("Open", "button")}`);
  await s.waitGone(dialog);
  for (let i = 0; i < 50 && opened(sb).length < 2; i++) await sleep(100);
  check(opened(sb)[1] === LOOKALIKE_SHOWN, `exactly the shown address (${opened(sb).join()})`);
  // A file link is not a link at all, and the shell refuses one asked for directly.
  check((await s.find(containing("a file", "a"))) === null, "file: does not become a link");
  const refused = await w
    .invoke("open_link", { url: "file:///etc/passwd", text: "x", confirmed: true })
    .then(
      () => "",
      (e: unknown) => String(e),
    );
  check(refused.includes("only http, https and mailto"), `file: refused (${refused})`);
  const credentials = await w
    .invoke("open_link", { url: "https://u:p@example.com/", text: "x", confirmed: false })
    .then(
      () => "",
      (e: unknown) => String(e),
    );
  check(credentials.includes("user name or password"), `credentials refused (${credentials})`);
  check(opened(sb).length === 2, "nothing else was opened");
  check((await s.run<string>("return location.origin")) === origin, "the window stayed");
}

/** The web app's sentences about where tokens are, as they are in the app. */
export async function wordingIsTheApps(w: Walk): Promise<void> {
  const s = w.s();
  await s.run("location.hash = '#/settings/servers'");
  const note = await s.textOf("//*[@data-testid='server-storage']", "the note");
  check(!note.includes("local storage"), `no local storage on the Servers page (${note})`);
  check(note.includes("dev.agentcode.desktop/servers.json"), `the list's file (${note})`);
  // No credential store on the walk's private bus: tokens go to the private file.
  check(note.includes("tokens.json"), `the tokens' place (${note})`);
  await w.click(containing("Add server", "button"));
  const dialog = await s.textOf(inDialog("Add a server", ""), "the dialog");
  check(!dialog.includes("local storage"), `no local storage in the dialog (${dialog})`);
  check(dialog.includes("Tokens are kept in"), "the dialog says where tokens are");
  await w.shot("wording-server-dialog");
  await w.click(inDialog("Add a server", text("Cancel", "button")));
}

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

/**
 * A WebSocket server, added in the server dialog and reached through the shell; the page's
 * own WebSocket is refused, and the shell carries only the handshake to an address that is
 * not in the list.
 */
export async function webSocketThroughTheShell(w: Walk): Promise<void> {
  const s = w.s();
  const sb = w.sb();
  const port = await freePort();
  const home = join(sb.root, "ws-server");
  const env = {
    ...sb.env,
    XDG_DATA_HOME: join(home, "data"),
    XDG_CONFIG_HOME: join(home, "config"),
  };
  const socket = join(sb.env.XDG_RUNTIME_DIR ?? "", "ws-server.sock");
  const server: ChildProcess = spawn(
    "agentcode",
    ["serve", "--listen", `127.0.0.1:${port}`, "--socket", socket, "--no-probe"],
    { env, stdio: "ignore" },
  );
  try {
    for (let i = 0; ; i++) {
      try {
        if ((await fetch(`http://127.0.0.1:${port}/healthz`)).ok) break;
      } catch (error) {
        if (i > 100) throw error;
      }
      await sleep(100);
    }
    const tokenFile = join(home, "token");
    agentcode(env, ["token", "create", "--socket", socket, "--no-start", "--save", tokenFile, "x"]);
    const token = readFileSync(tokenFile, "utf8").trim();
    const url = `ws://127.0.0.1:${port}/ws`;

    // The page itself cannot open a WebSocket: the policy allows only the shell.
    const blocked = await s.runAsync<string>(
      `const done = arguments[arguments.length - 1];
       document.addEventListener("securitypolicyviolation",
         (e) => done("refused: " + e.violatedDirective), { once: true });
       try { new WebSocket(arguments[0]); } catch (e) { done("refused: " + e.name); }
       setTimeout(() => done("opened"), 3000);`,
      url,
    );
    check(blocked.startsWith("refused"), `the page's own WebSocket is refused (${blocked})`);

    // Not in the list: the shell carries the handshake only.
    const link = await w.invoke<number>("link_open", {
      target: { kind: "web_socket", url },
      onEvent: await s.run<string>(
        "return '__CHANNEL__:' + window.__TAURI_INTERNALS__.transformCallback(() => {})",
      ),
    });
    const refused = await w
      .invoke("link_send", {
        id: link,
        messages: [JSON.stringify({ jsonrpc: "2.0", id: 1, method: "session/list", params: {} })],
      })
      .then(
        () => "",
        (e: unknown) => String(e),
      );
    check(refused.includes("not in the list"), `only the handshake goes out (${refused})`);
    await w.invoke("link_close", { id: link });

    // Added in the server dialog: checked through the shell, saved, then connected.
    await s.run("location.hash = '#/settings/servers'");
    await w.click(containing("Add server", "button"));
    const address = await s.waitFor(inDialog("Add a server", "//input[@autocomplete='url']"));
    await s.type(address, url);
    await s.type(await s.waitFor(inDialog("Add a server", "//input[@type='password']")), token);
    await w.click(inDialog("Add a server", text("Connect", "button")));
    await s.waitGone("//*[@role='dialog']", "the dialog", 20_000);
    // A new server becomes the current one.
    const list = await w.invoke<{ servers: { id: string; url: string }[]; currentId: string }>(
      "servers_load",
    );
    const added = list.servers.find((x) => x.url === url);
    check(added !== undefined && list.currentId === added.id, "it is saved and current");
    await sleep(1000);
    await s.waitFor(text("Connected to agentcode"), "connected to it", 20_000);
    await w.shot("websocket-server");
    // Back to this computer for the rest of the walk.
    await w.click(
      `//li[.//*[normalize-space()='local://this-computer']]${text("Use", "button")}`,
      "Use this computer",
    );
    await s.waitFor(text("Connected to agentcode"), "connected to this computer", 20_000);
  } finally {
    server.kill("SIGTERM");
  }
}

function agentcode(env: Record<string, string>, args: string[]): void {
  const r = spawnSync("agentcode", args, { env, stdio: "ignore" });
  if (r.status !== 0) throw new Error(`agentcode ${args.join(" ")} failed (${r.status})`);
}
