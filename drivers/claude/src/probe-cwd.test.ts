// Probing in the directory the server names: a relative `path` runs the program from that
// directory, never a same-named decoy in the bridge's (here: the test's) own working directory;
// without a directory the probe behaves as before. Claude itself is the fake SDK; the `claude`
// program that `--version` runs is a real script. This file changes the working directory, so it
// keeps its tests to itself (Vitest runs each file in its own process).

import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { FakeSdk } from "./fake.js";
import { isBare, systemInstallation } from "./install.js";
import { probeClaude } from "./probe.js";

/** Prints 1.2.3 when run in a directory named `project`, else 0.0.1. */
const CLAUDE = `#!/bin/sh
case "$(pwd -P)" in
  */project) echo "1.2.3 (Claude Code)" ;;
  *) echo "0.0.1 (Claude Code)" ;;
esac
`;

/** Leaves a mark, then answers like Claude. */
const DECOY = `#!/bin/sh
touch "$(pwd -P)/decoy-ran"
echo "6.6.6 (Claude Code)"
`;

const root = realpathSync(mkdtempSync(join(tmpdir(), "ac-driver-claude-probe-")));
const project = join(root, "project");
const server = join(root, "server");
const original = process.cwd();

function writeExe(path: string, body: string): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, body);
  chmodSync(path, 0o755);
}

beforeAll(() => {
  writeExe(join(project, "bin/claude"), CLAUDE);
  writeExe(join(server, "bin/claude"), DECOY);
  writeExe(join(server, "only-here"), CLAUDE);
  process.chdir(server);
});

afterAll(() => {
  process.chdir(original);
  rmSync(root, { recursive: true, force: true });
});

function probe(path: string, cwd: string | undefined, sdk = new FakeSdk()) {
  return probeClaude(
    { agent_id: "claude", agent_settings: { path }, ...(cwd === undefined ? {} : { cwd }) },
    { sdk: async () => sdk, install: systemInstallation, timeoutMs: 1_000 },
  );
}

describe.skipIf(process.platform === "win32")("probe in a directory", () => {
  it("runs a relative path from the named directory, not the decoy in ours", async () => {
    for (const path of ["./bin/claude", "bin/claude"]) {
      const sdk = new FakeSdk();
      const report = await probe(path, project, sdk);
      expect(report).toMatchObject({ installed: true, version: "1.2.3", authenticated: true });
      expect(sdk.last.options.cwd).toBe(project);
      expect(sdk.last.options.pathToClaudeCodeExecutable).toBe(join(project, "bin/claude"));
      // Whatever the directory, a probe loads only the user's own settings.
      expect(sdk.last.options.settingSources).toEqual(["user"]);
      expect(sdk.last.options.strictMcpConfig).toBe(true);
      expect(existsSync(join(server, "decoy-ran"))).toBe(false);
    }
  });

  it("without a directory, behaves as before", async () => {
    const sdk = new FakeSdk();
    const report = await probe("./bin/claude", undefined, sdk);
    expect(report).toMatchObject({ installed: true, version: "6.6.6" });
    expect(sdk.last.options.cwd).toBe(tmpdir());
    // The file `--version` ran, as an absolute path: Claude starts in the temporary directory,
    // where a relative path would name a file anyone can put there.
    expect(sdk.last.options.pathToClaudeCodeExecutable).toBe(join(server, "bin/claude"));
    expect(sdk.last.options.settingSources).toEqual(["user"]);
    rmSync(join(server, "decoy-ran"));
  });

  it("reports a program that starts and exits as failing", async () => {
    const sdk = new FakeSdk();
    const exited = Promise.reject(new Error("Claude Code process exited with code 1"));
    exited.catch(() => {});
    sdk.init = exited;
    const report = await probe("./bin/claude", project, sdk);
    // Installed, a reason, and nothing learned: the server shows it as an error.
    expect(report.installed).toBe(true);
    expect(report.message).toContain("exited with code 1");
    expect(report.authenticated).toBeUndefined();
    expect(report.capabilities).toBeUndefined();
  });

  it("reports a missing program as not installed, and never looks in our own directory", async () => {
    for (const path of ["./bin/missing", "./only-here", "agentcode-no-such-claude-xyz"]) {
      const report = await probe(path, project);
      expect(report.installed, path).toBe(false);
      expect(report.message).toContain(path);
    }
    expect(existsSync(join(server, "decoy-ran"))).toBe(false);
  });
});

describe("a relative directory", () => {
  it("is refused: it would mean a directory in our own", async () => {
    const sdk = new FakeSdk();
    const report = await probe("./bin/claude", "server", sdk);
    expect(report.installed).toBe(false);
    expect(report.message).toContain("not an absolute path");
    expect(sdk.queries).toHaveLength(0);
    expect(existsSync(join(server, "decoy-ran"))).toBe(false);
  });
});

describe("install", () => {
  it("tells bare names from paths", () => {
    expect(isBare("claude")).toBe(true);
    expect(isBare("./claude")).toBe(false);
    expect(isBare("bin/claude")).toBe(false);
    expect(isBare("/usr/bin/claude")).toBe(false);
  });
});
