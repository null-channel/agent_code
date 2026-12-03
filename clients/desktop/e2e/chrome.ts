// Headless Chrome through the DevTools protocol, for checks at true phone sizes (WebKit's
// MiniBrowser keeps a toolbar and a least window width). Its profile is a directory in the
// walk's sandbox, background networking is off, and the only address the script talks to is
// the browser's local DevTools port. Used by small-screens.ts when Chrome is installed.

import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** The Chrome to use: CHROME, else the first of the usual names on PATH. */
export function findChrome(path: string): string | null {
  if (process.env.CHROME !== undefined) return process.env.CHROME;
  for (const dir of path.split(":")) {
    for (const name of ["google-chrome", "chromium", "chromium-browser"]) {
      if (existsSync(join(dir, name))) return join(dir, name);
    }
  }
  return null;
}

export class Chrome {
  private next = 0;
  private readonly waiting = new Map<number, (v: { result?: unknown; error?: unknown }) => void>();

  private readonly child: ChildProcess;
  private readonly ws: WebSocket;

  private constructor(child: ChildProcess, ws: WebSocket) {
    this.child = child;
    this.ws = ws;
    ws.addEventListener("message", (e) => {
      const msg = JSON.parse(String(e.data)) as { id?: number; result?: unknown; error?: unknown };
      if (msg.id !== undefined) this.waiting.get(msg.id)?.(msg);
    });
  }

  /** Starts Chrome headless with its profile under `dir` and the environment `env`. */
  static async start(binary: string, dir: string, env: Record<string, string>): Promise<Chrome> {
    const profile = join(dir, "chrome-profile");
    mkdirSync(profile, { recursive: true });
    const child = spawn(
      binary,
      [
        "--headless=new",
        `--user-data-dir=${profile}`,
        "--remote-debugging-port=0",
        "--remote-debugging-address=127.0.0.1",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--disable-extensions",
        "--disable-gpu",
        "about:blank",
      ],
      { env, stdio: "ignore" },
    );
    const portFile = join(profile, "DevToolsActivePort");
    for (let i = 0; !existsSync(portFile); i++) {
      if (i > 100) throw new Error("Chrome did not start");
      await sleep(100);
    }
    const port = readFileSync(portFile, "utf8").split("\n")[0];
    const targets = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as {
      type: string;
      webSocketDebuggerUrl: string;
    }[];
    const page = targets.find((t) => t.type === "page");
    if (page === undefined) throw new Error("Chrome has no page");
    const ws = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", reject, { once: true });
    });
    return new Chrome(child, ws);
  }

  send<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
    this.next += 1;
    const id = this.next;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => {
      this.waiting.set(id, (msg) => {
        this.waiting.delete(id);
        if (msg.error !== undefined) reject(new Error(`${method}: ${JSON.stringify(msg.error)}`));
        else resolve(msg.result as T);
      });
    });
  }

  /** Evaluates `body` (a function body) with `args`; returns its value. */
  async run<T>(body: string, ...args: unknown[]): Promise<T> {
    const expression = `(function () { ${body} }).apply(null, ${JSON.stringify(args)})`;
    const r = await this.send<{ result: { value: T } }>("Runtime.evaluate", {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    return r.result.value;
  }

  async go(url: string): Promise<void> {
    await this.send("Page.navigate", { url });
    await sleep(1500);
  }

  /** A phone's viewport: `width` x `height` CSS pixels, touch, no scrollbars taking room. */
  async viewport(width: number, height: number): Promise<void> {
    await this.send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile: true,
    });
    await sleep(600);
  }

  async screenshot(file: string): Promise<void> {
    const r = await this.send<{ data: string }>("Page.captureScreenshot", { format: "png" });
    writeFileSync(file, Buffer.from(r.data, "base64"));
  }

  stop(): void {
    this.ws.close();
    this.child.kill("SIGTERM");
  }
}
