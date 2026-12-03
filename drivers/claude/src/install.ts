// Finding the `claude` program the user installed, and its version. The bridge never ships,
// downloads or modifies it (architecture.md section 11, O1, rule 1).

import { execFile } from "node:child_process";
import { constants } from "node:fs";
import { access, stat } from "node:fs/promises";
import { delimiter, isAbsolute, join, resolve, sep } from "node:path";

/** How the bridge looks for Claude. Replaced in tests. */
export interface Installation {
  /**
   * The executable, as an absolute path: `explicit` when set and runnable, else `claude` on PATH.
   * With `cwd` (the directory Claude will run in), a relative `explicit` path is resolved against
   * `cwd`, never against the bridge's own working directory; without one, against the bridge's
   * (as before). A bare name (`claude-beta`) is looked up on PATH.
   */
  locate(explicit: string | undefined, cwd?: string): Promise<string | undefined>;
  /** The output of `<path> --version` run in `cwd` (default: ours), or `undefined` when it does not run. */
  version(path: string, cwd?: string): Promise<string | undefined>;
}

/** Where to read about installing Claude. Text only; the bridge fetches nothing. */
export const INSTALL_URL = "https://code.claude.com/docs/en/setup";

/** The real lookup: PATH and the file system. */
export const systemInstallation: Installation = {
  async locate(explicit, cwd) {
    if (explicit === undefined) return findOnPath("claude", process.env.PATH ?? "");
    if (isBare(explicit)) return findOnPath(explicit, process.env.PATH ?? "");
    // Always absolute: Claude is started with its own `cwd` (the temporary directory when a probe
    // names none), and a relative path given to it would be looked up there, not where it was
    // found.
    const path = isAbsolute(explicit) ? explicit : resolve(cwd ?? process.cwd(), explicit);
    return (await isRunnable(path)) ? path : undefined;
  },
  version(path, cwd) {
    return new Promise((done) => {
      const options = { timeout: 15_000, windowsHide: true, ...(cwd === undefined ? {} : { cwd }) };
      execFile(path, ["--version"], options, (err, stdout) => {
        if (err !== null) done(undefined);
        else done(parseVersion(String(stdout)));
      });
    });
  },
};

/** True for a bare program name (`claude`), false for any path (`./claude`, `bin/claude`). */
export function isBare(program: string): boolean {
  return program !== "" && !program.includes("/") && !program.includes(sep);
}

/** The first `x.y.z` in `claude --version` output (`2.1.335 (Claude Code)` gives `2.1.335`). */
export function parseVersion(output: string): string | undefined {
  return /\d+\.\d+\.\d+[^\s)]*/.exec(output)?.[0];
}

/** Searches `pathVar` for a runnable `name` (with Windows extensions on Windows). */
export async function findOnPath(name: string, pathVar: string): Promise<string | undefined> {
  const exts = process.platform === "win32" ? ["", ".exe", ".cmd", ".bat"] : [""];
  for (const dir of pathVar.split(delimiter)) {
    if (dir === "" || !isAbsolute(dir)) continue;
    for (const ext of exts) {
      const candidate = join(dir, name + ext);
      if (await isRunnable(candidate)) return candidate;
    }
  }
  return undefined;
}

async function isRunnable(path: string): Promise<boolean> {
  try {
    const s = await stat(path);
    if (!s.isFile()) return false;
    await access(path, process.platform === "win32" ? constants.F_OK : constants.X_OK);
    return true;
  } catch {
    return false;
  }
}
