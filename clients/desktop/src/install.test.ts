// scripts/install.sh and scripts/uninstall.sh in a temporary HOME, with stand-in executables
// and without the Claude driver (which would fetch from the npm registry): what the install
// writes, that the uninstall removes exactly that, and that the install never writes over a
// file it did not put there (the uninstall would then delete the person's own file).

import { execFileSync } from "node:child_process";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

const scripts = join(import.meta.dirname, "../scripts");

let root: string;
let home: string;
let release: string;

function run(script: string, extra: Record<string, string> = {}): { ok: boolean; out: string } {
  try {
    const out = execFileSync("bash", [join(scripts, script)], {
      env: {
        PATH: process.env.PATH ?? "/usr/bin:/bin",
        HOME: home,
        AGENTCODE_RELEASE_DIR: release,
        AGENTCODE_SKIP_CLAUDE: "1",
        ...extra,
      },
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    return { ok: true, out };
  } catch (error) {
    const e = error as { stdout?: string; stderr?: string };
    return { ok: false, out: `${e.stdout ?? ""}${e.stderr ?? ""}` };
  }
}

/** Every path under `dir`, relative, sorted. */
function tree(dir: string): string[] {
  const found: string[] = [];
  const walk = (d: string, rel: string) => {
    for (const name of readdirSync(d)) {
      const p = join(d, name);
      const r = rel === "" ? name : `${rel}/${name}`;
      found.push(r);
      if (lstatSync(p).isDirectory()) walk(p, r);
    }
  };
  walk(dir, "");
  return found.sort();
}

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "agentcode-install-test-"));
  home = join(root, "home");
  release = join(root, "release");
  mkdirSync(home);
  mkdirSync(release);
  for (const name of ["agentcode-desktop", "agentcode"]) {
    writeFileSync(join(release, name), `#!/bin/sh\necho ${name}\n`, { mode: 0o755 });
  }
});

afterEach(() => {
  rmSync(root, { recursive: true, force: true });
});

describe("install.sh and uninstall.sh", () => {
  it("installs for the user and the uninstall removes exactly that", () => {
    const before = tree(home);
    const installed = run("install.sh");
    expect(installed.ok, installed.out).toBe(true);
    const share = join(home, ".local/share");
    const prefix = join(share, "agentcode-desktop");
    expect(existsSync(join(prefix, "bin/agentcode-desktop"))).toBe(true);
    expect(existsSync(join(prefix, "bin/agentcode"))).toBe(true);
    expect(
      readFileSync(join(share, "applications/dev.agentcode.desktop.desktop"), "utf8"),
    ).toContain(`Exec="${prefix}/bin/agentcode-desktop"`);
    expect(lstatSync(join(home, ".local/bin/agentcode-desktop")).isSymbolicLink()).toBe(true);
    // Installing again replaces it.
    const again = run("install.sh");
    expect(again.ok, again.out).toBe(true);
    const removed = run("uninstall.sh", {});
    expect(removed.ok, removed.out).toBe(true);
    expect(tree(home)).toEqual(before);
  });

  it("keeps the person's own files that were there before", () => {
    mkdirSync(join(home, ".local/bin"), { recursive: true });
    writeFileSync(join(home, ".local/bin/mine"), "mine");
    mkdirSync(join(home, ".local/share/applications"), { recursive: true });
    writeFileSync(join(home, ".local/share/applications/other.desktop"), "x");
    const before = tree(home);
    expect(run("install.sh").ok).toBe(true);
    expect(run("uninstall.sh").ok).toBe(true);
    expect(tree(home)).toEqual(before);
  });

  it("refuses to write over a file it did not install", () => {
    mkdirSync(join(home, ".local/bin"), { recursive: true });
    writeFileSync(join(home, ".local/bin/agentcode-desktop"), "someone else's");
    const result = run("install.sh");
    expect(result.ok).toBe(false);
    expect(result.out).toContain("already exists");
    expect(readFileSync(join(home, ".local/bin/agentcode-desktop"), "utf8")).toBe("someone else's");
    expect(existsSync(join(home, ".local/share/agentcode-desktop"))).toBe(false);
  });

  it("refuses a prefix whose bin directory is ~/.local/bin", () => {
    mkdirSync(join(home, ".local/bin"), { recursive: true });
    writeFileSync(join(home, ".local/bin/agentcode"), "my own agentcode");
    const result = run("install.sh", { AGENTCODE_PREFIX: join(home, ".local") });
    expect(result.ok).toBe(false);
    expect(readFileSync(join(home, ".local/bin/agentcode"), "utf8")).toBe("my own agentcode");
  });
});
