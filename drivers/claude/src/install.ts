// Finding the `claude` program the user installed, and its version. The bridge never ships,
// downloads or modifies it (architecture.md section 11, O1, rule 1).

import { execFile } from "node:child_process";
import { constants } from "node:fs";
import { access, stat } from "node:fs/promises";
import { delimiter, isAbsolute, join } from "node:path";

/** How the bridge looks for Claude. Replaced in tests. */
export interface Installation {
  /** The executable: `explicit` when set and runnable, else `claude` on PATH. */
  locate(explicit: string | undefined): Promise<string | undefined>;
  /** The output of `<path> --version`, or `undefined` when it does not run. */
  version(path: string): Promise<string | undefined>;
}

/** Where to read about installing Claude. Text only; the bridge fetches nothing. */
export const INSTALL_URL = "https://code.claude.com/docs/en/setup";

/** The real lookup: PATH and the file system. */
export const systemInstallation: Installation = {
  async locate(explicit) {
    if (explicit !== undefined) return (await isRunnable(explicit)) ? explicit : undefined;
    return findOnPath("claude", process.env.PATH ?? "");
  },
  version(path) {
    return new Promise((resolve) => {
      execFile(path, ["--version"], { timeout: 15_000, windowsHide: true }, (err, stdout) => {
        if (err !== null) resolve(undefined);
        else resolve(parseVersion(String(stdout)));
      });
    });
  },
};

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
