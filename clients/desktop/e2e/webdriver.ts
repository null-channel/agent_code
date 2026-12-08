// A small W3C WebDriver client over fetch, enough to drive the app's window through
// WebKitWebDriver: sessions, elements by XPath, clicks, typing, scripts and screenshots.
// No dependencies; the only address it talks to is the local driver it was given.

/** WebDriver's key for an element reference in JSON. */
const ELEMENT_KEY = "element-6066-11e4-a52e-4f735466cecf";

/** The app's frame once its connection is connected (its `data-connection`). */
export const CONNECTED_SERVER = "//*[@data-connection='connected']";

/** Keys for `type` (WebDriver's code points). */
export const Keys = {
  enter: "",
  escape: "",
  shift: "",
  control: "",
} as const;

export class WebDriverError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(`${code}: ${message}`);
    this.code = code;
  }
}

export interface Element {
  readonly id: string;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** Quotes text for an XPath string literal (XPath 1.0 has no escapes). */
export function xpathLiteral(text: string): string {
  if (!text.includes("'")) return `'${text}'`;
  if (!text.includes('"')) return `"${text}"`;
  return `concat(${text
    .split("'")
    .map((part) => `'${part}'`)
    .join(`, "'", `)})`;
}

export class Session {
  private readonly base: string;
  readonly id: string;

  constructor(base: string, id: string) {
    this.base = base;
    this.id = id;
  }

  /** Starts a session whose browser is `binary` (the app), through a WebKitWebDriver at `base`. */
  static async start(base: string, binary: string, args: readonly string[] = []): Promise<Session> {
    const value = await request<{ sessionId: string }>(base, "POST", "/session", {
      capabilities: {
        alwaysMatch: { "webkitgtk:browserOptions": { binary, args } },
      },
    });
    return new Session(base, value.sessionId);
  }

  private call<T>(method: string, path: string, body?: unknown): Promise<T> {
    return request<T>(this.base, method, `/session/${this.id}${path}`, body);
  }

  async end(): Promise<void> {
    await this.call("DELETE", "");
  }

  /** Runs `script` (a function body) in the page; its return value comes back as JSON. */
  run<T>(script: string, ...args: unknown[]): Promise<T> {
    return this.call<T>("POST", "/execute/sync", { script, args });
  }

  /** Runs `script` with a `done` callback as its last argument. */
  runAsync<T>(script: string, ...args: unknown[]): Promise<T> {
    return this.call<T>("POST", "/execute/async", { script, args });
  }

  async find(xpath: string): Promise<Element | null> {
    const found = await this.elements(xpath);
    for (const raw of found) {
      const el = { id: raw[ELEMENT_KEY] ?? "" };
      if (await this.displayed(el)) return el;
    }
    return null;
  }

  /**
   * What `xpath` matches now. The driver can fail the search itself with a stale element
   * when the page redraws while it looks: the search is made again, since neither "found"
   * nor "not there" is known.
   */
  private async elements(xpath: string): Promise<Record<string, string>[]> {
    for (let attempt = 0; ; attempt++) {
      try {
        return await this.call<Record<string, string>[]>("POST", "/elements", {
          using: "xpath",
          value: xpath,
        });
      } catch (error) {
        const stale = error instanceof WebDriverError && error.code.startsWith("stale");
        if (!stale || attempt >= 5) throw error;
        await sleep(100);
      }
    }
  }

  async displayed(el: Element): Promise<boolean> {
    try {
      return await this.call<boolean>("GET", `/element/${el.id}/displayed`);
    } catch {
      return false;
    }
  }

  /** Waits until a displayed element matches `xpath`. */
  async waitFor(xpath: string, what = xpath, timeoutMs = 15_000): Promise<Element> {
    const until = Date.now() + timeoutMs;
    for (;;) {
      const el = await this.find(xpath);
      if (el !== null) return el;
      if (Date.now() > until) throw new Error(`timed out waiting for ${what}`);
      await sleep(150);
    }
  }

  /** Waits until no displayed element matches `xpath`. */
  async waitGone(xpath: string, what = xpath, timeoutMs = 15_000): Promise<void> {
    const until = Date.now() + timeoutMs;
    while ((await this.find(xpath)) !== null) {
      if (Date.now() > until) throw new Error(`timed out waiting for ${what} to go`);
      await sleep(150);
    }
  }

  /** Waits until `check` (a script returning a value) returns something truthy. */
  async waitUntil<T>(script: string, what: string, timeoutMs = 15_000): Promise<T> {
    const until = Date.now() + timeoutMs;
    for (;;) {
      const value = await this.run<T>(script);
      if (value) return value;
      if (Date.now() > until) throw new Error(`timed out waiting for ${what}`);
      await sleep(150);
    }
  }

  async click(el: Element): Promise<void> {
    await this.call("POST", `/element/${el.id}/click`, {});
  }

  /** A pointer click at a point of the page's viewport (not on an element's centre). */
  async clickAt(x: number, y: number): Promise<void> {
    await this.call("POST", "/actions", {
      actions: [
        {
          type: "pointer",
          id: "mouse",
          parameters: { pointerType: "mouse" },
          actions: [
            { type: "pointerMove", duration: 0, origin: "viewport", x, y },
            { type: "pointerDown", button: 0 },
            { type: "pointerUp", button: 0 },
          ],
        },
      ],
    });
  }

  async type(el: Element, text: string): Promise<void> {
    await this.call("POST", `/element/${el.id}/value`, { text });
  }

  async clear(el: Element): Promise<void> {
    await this.call("POST", `/element/${el.id}/clear`, {});
  }

  async text(el: Element): Promise<string> {
    return this.call<string>("GET", `/element/${el.id}/text`);
  }

  /**
   * The text of what `xpath` finds, once it is there. Finding an element and reading it are
   * two calls, and the page may redraw it in between (a "loading" line replaced by the
   * content): then it is found again.
   */
  async textOf(xpath: string, what = xpath, timeoutMs = 15_000): Promise<string> {
    const until = Date.now() + timeoutMs;
    for (;;) {
      const el = await this.waitFor(xpath, what, timeoutMs);
      try {
        return await this.text(el);
      } catch (error) {
        const stale = error instanceof WebDriverError && error.code === "stale element reference";
        if (!stale || Date.now() > until) throw error;
      }
    }
  }

  /** The page's visible text. */
  bodyText(): Promise<string> {
    return this.run<string>("return document.body.innerText");
  }

  /** The window's content as a PNG. */
  async screenshot(): Promise<Buffer> {
    const b64 = await this.call<string>("GET", "/screenshot");
    return Buffer.from(b64, "base64");
  }

  /** Loads `url` in the browser (not in the app, whose shell refuses other pages). */
  async go(url: string): Promise<void> {
    await this.call("POST", "/url", { url });
  }

  async setWindowSize(width: number, height: number): Promise<void> {
    await this.call("POST", "/window/rect", { width, height });
  }
}

async function request<T>(base: string, method: string, path: string, body?: unknown): Promise<T> {
  const response = await fetch(`${base}${path}`, {
    method,
    headers: body === undefined ? {} : { "Content-Type": "application/json" },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const json = (await response.json()) as {
    value: T & { error?: string; message?: string };
  };
  const value = json.value;
  if (!response.ok || (value !== null && typeof value === "object" && "error" in value)) {
    const v = value as { error?: string; message?: string };
    throw new WebDriverError(v.error ?? String(response.status), v.message ?? "");
  }
  return value;
}
