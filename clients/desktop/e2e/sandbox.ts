// The walk's sandbox: everything the app touches is in one temporary directory, and every
// process it starts is stopped at the end.
//
// - XDG_CONFIG_HOME, XDG_DATA_HOME, XDG_CACHE_HOME, XDG_RUNTIME_DIR (0700) and HOME are
//   directories under it, so the person's own configuration, data and server are untouched;
// - a virtual display (Xvfb, a display number it picks itself), never the person's;
// - a private D-Bus session bus with no service files, so no credential store or
//   notification server of the person's is reached (or started); a stand-in notification
//   server (notifications.py) runs on it when python3 with PyGObject is there;
// - WebKitWebDriver on a free local port, which starts the app with automation on;
// - stand-ins for the agent programs (codex, claude) and for `gh` and `ssh` first on PATH, so
//   no real agent runs and nothing reaches GitHub or another computer;
// - a stand-in for `xdg-open` and `open` first on PATH that records what it was asked to
//   open (`openedLog`), so a link clicked in the app never reaches a real browser;
// - a stand-in login shell (`SHELL`), so the app asks it for its environment and nobody's
//   real shell or startup files are run; it sets one variable of its own (`SHELL_MARK`),
//   which the server the app starts must then have.
//
// The environment is built from nothing but PATH and the locale, not inherited.

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

export interface Sandbox {
  readonly root: string;
  readonly env: Record<string, string>;
  readonly display: string;
  /** The WebKitWebDriver's address. */
  readonly driver: string;
  /** Where the stand-in `xdg-open` records each address it was given, one per line. */
  readonly openedLog: string;
  /** Where the stand-in notification server logs Notify calls; null when it is not running. */
  readonly notifyLog: string | null;
  /** A directory for screenshots and logs that is kept after `stop`. */
  readonly out: string;
  /** Runs a command with the sandbox's environment; returns its output. */
  exec(file: string, args: readonly string[]): string;
  /** Stops every process started in the sandbox and removes it (but not `out`). */
  stop(): Promise<void>;
}

const BUS_CONFIG = (dir: string) => `<!DOCTYPE busconfig PUBLIC
 "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=${dir}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
`;

/**
 * Programs the server would find on PATH and run: the agents its built-in drivers check, and
 * `gh` and `ssh`, which it runs to make a GitHub repository and to reach another computer.
 * None of the real ones runs in a walk.
 */
const AGENT_PROGRAMS = ["codex", "claude", "gh", "ssh"];
const STAND_IN = '#!/bin/sh\necho "not available in the end-to-end walk" >&2\nexit 127\n';

/** What the stand-in login shell's "startup file" sets, as it reads in an environment. */
export const SHELL_MARK = "AGENTCODE_E2E_FROM_SHELL=startup-file";
/**
 * A stand-in login shell: sets its variable as a startup file would, then answers the
 * question it is asked after `-c` with /bin/sh. PATH is left as it is, so the stand-in
 * agent programs stay first.
 */
const LOGIN_SHELL = `#!/bin/sh
${SHELL_MARK}; export ${SHELL_MARK.split("=")[0]}
while [ "$1" != "-c" ]; do shift; done
exec /bin/sh -c "$2"
`;

/** The programs the app opens links with. */
const OPENERS = ["xdg-open", "open"];
/** A stand-in opener: records its arguments, one per line, and opens nothing. */
const opener = (log: string) =>
  `#!/bin/sh\nfor a in "$@"; do printf '%s\\n' "$a" >> '${log}'; done\n`;

function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      const port = typeof address === "object" && address !== null ? address.port : 0;
      server.close(() => resolve(port));
    });
  });
}

/** Reads a child's stdout (or another fd) until a line matches. */
function firstLine(
  child: ChildProcess,
  stream: NodeJS.ReadableStream,
  what: string,
  timeoutMs = 10_000,
): Promise<string> {
  return new Promise((resolve, reject) => {
    let buf = "";
    const timer = setTimeout(() => reject(new Error(`${what} did not start`)), timeoutMs);
    stream.on("data", (chunk: Buffer) => {
      buf += chunk.toString();
      const nl = buf.indexOf("\n");
      if (nl >= 0) {
        clearTimeout(timer);
        resolve(buf.slice(0, nl).trim());
      }
    });
    child.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`${what} exited (${code})`));
    });
  });
}

function hasPythonGi(): boolean {
  try {
    execFileSync("python3", ["-c", "from gi.repository import Gio"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

/** Processes whose environment mentions `root` (the app, the servers it started). */
function processesUnder(root: string): number[] {
  const pids: number[] = [];
  for (const name of readdirSync("/proc")) {
    if (!/^\d+$/.test(name) || Number(name) === process.pid) continue;
    try {
      if (readFileSync(`/proc/${name}/environ`).includes(root)) pids.push(Number(name));
    } catch {
      // Gone, or not ours.
    }
  }
  return pids;
}

/**
 * The environment of every `agentcode serve` running under `root`, one list of
 * `NAME=value` per server.
 */
export function serverEnvironments(root: string): string[][] {
  const found: string[][] = [];
  for (const pid of processesUnder(root)) {
    try {
      const args = readFileSync(`/proc/${pid}/cmdline`, "utf8").split("\0");
      if (!args.includes("serve")) continue;
      found.push(readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").filter(Boolean));
    } catch {
      // Gone meanwhile.
    }
  }
  return found;
}

function signal(pids: readonly number[], sig: NodeJS.Signals): void {
  for (const pid of pids) {
    try {
      process.kill(pid, sig);
    } catch {
      // Already gone.
    }
  }
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export async function startSandbox(options: {
  readonly pathPrepend: readonly string[];
  readonly out: string;
  readonly extraEnv?: Record<string, string>;
}): Promise<Sandbox> {
  const root = mkdtempSync(join(tmpdir(), "agentcode-e2e-"));
  const dir = (name: string, mode = 0o755) => {
    const p = join(root, name);
    mkdirSync(p, { recursive: true, mode });
    return p;
  };
  // Real agent programs installed on this machine are hidden behind stand-ins that fail, so
  // the server's agent checks run nothing real (no model, no network) during the walk.
  const shims = dir("shims");
  for (const program of AGENT_PROGRAMS) {
    writeFileSync(join(shims, program), STAND_IN, { mode: 0o755 });
  }
  const openedLog = join(root, "opened.log");
  writeFileSync(openedLog, "");
  for (const program of OPENERS) {
    writeFileSync(join(shims, program), opener(openedLog), { mode: 0o755 });
  }
  // Named for a shell the app knows how to ask; in a directory of its own, off PATH.
  const loginShell = join(dir("shell"), "zsh");
  writeFileSync(loginShell, LOGIN_SHELL, { mode: 0o755 });
  const env: Record<string, string> = {
    PATH: [shims, ...options.pathPrepend, process.env.PATH ?? "/usr/bin:/bin"].join(":"),
    SHELL: loginShell,
    LANG: process.env.LANG ?? "C.UTF-8",
    HOME: dir("home"),
    XDG_CONFIG_HOME: dir("config"),
    XDG_DATA_HOME: dir("data"),
    XDG_CACHE_HOME: dir("cache"),
    XDG_RUNTIME_DIR: dir("run", 0o700),
    AGENTCODE_MOCK_DRIVER: "1",
    TAURI_WEBVIEW_AUTOMATION: "true",
    // No accessibility bus on the private session bus.
    NO_AT_BRIDGE: "1",
    ...options.extraEnv,
  };
  mkdirSync(options.out, { recursive: true });
  const children: ChildProcess[] = [];
  const started = (child: ChildProcess) => {
    children.push(child);
    return child;
  };

  const stop = async () => {
    for (const child of children.reverse()) child.kill("SIGTERM");
    signal(processesUnder(root), "SIGTERM");
    await sleep(1000);
    signal(processesUnder(root), "SIGKILL");
    for (const child of children) child.kill("SIGKILL");
    if (process.env.AGENTCODE_E2E_KEEP !== "1") rmSync(root, { recursive: true, force: true });
  };

  try {
    // The display: Xvfb writes the number it chose to fd 3.
    const xvfb = started(
      spawn("Xvfb", ["-displayfd", "3", "-screen", "0", "1280x860x24", "-nolisten", "tcp"], {
        env,
        stdio: ["ignore", "ignore", "ignore", "pipe"],
      }),
    );
    const fd3 = xvfb.stdio[3] as NodeJS.ReadableStream;
    const display = `:${await firstLine(xvfb, fd3, "Xvfb")}`;
    env.DISPLAY = display;

    // The private session bus.
    const busConf = join(root, "bus.conf");
    writeFileSync(busConf, BUS_CONFIG(dir("bus", 0o700)));
    const bus = started(
      spawn("dbus-daemon", [`--config-file=${busConf}`, "--nofork", "--print-address=1"], {
        env,
        stdio: ["ignore", "pipe", "ignore"],
      }),
    );
    env.DBUS_SESSION_BUS_ADDRESS = await firstLine(
      bus,
      bus.stdout as NodeJS.ReadableStream,
      "dbus",
    );

    let notifyLog: string | null = null;
    if (hasPythonGi()) {
      const log = join(options.out, "notifications.jsonl");
      writeFileSync(log, "");
      const server = started(
        spawn("python3", [new URL("./notifications.py", import.meta.url).pathname, log], {
          env,
          stdio: ["ignore", "pipe", "inherit"],
        }),
      );
      await firstLine(server, server.stdout as NodeJS.ReadableStream, "notification server");
      notifyLog = log;
    }

    const port = await freePort();
    started(
      spawn("WebKitWebDriver", [`--port=${port}`, "--host=127.0.0.1"], {
        env,
        stdio: ["ignore", "ignore", "inherit"],
      }),
    );
    const driver = `http://127.0.0.1:${port}`;
    for (let i = 0; ; i++) {
      try {
        await fetch(`${driver}/status`);
        break;
      } catch (error) {
        if (i > 50) throw error;
        await sleep(100);
      }
    }

    return {
      root,
      env,
      display,
      driver,
      openedLog,
      notifyLog,
      out: options.out,
      exec: (file, args) => execFileSync(file, args, { env, encoding: "utf8" }),
      stop,
    };
  } catch (error) {
    await stop();
    throw error;
  }
}
