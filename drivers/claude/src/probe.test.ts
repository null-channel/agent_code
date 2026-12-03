// Probe, settings and mapping tests. The SDK is the hand-written fake in ./fake.ts.

import { DriverError } from "@agentcode/driver-sdk";
import { describe, expect, it } from "vitest";
import { FakeSdk, fakeInit, fakeInstall } from "./fake.js";
import { findOnPath, parseVersion } from "./install.js";
import { probeClaude, SIGN_IN_MESSAGE } from "./probe.js";
import { accountState, stopReasonOf } from "./results.js";
import { allowedSources, parseSettings } from "./settings.js";
import { decodeToken, encodeToken } from "./token.js";
import { diffBlock, toolInfo, toolResultBody } from "./tools.js";

describe("probe", () => {
  it("says how to install Claude when it is missing", async () => {
    const report = await probeClaude(
      { agent_id: "claude" },
      { sdk: async () => new FakeSdk(), install: fakeInstall(false) },
    );
    expect(report.installed).toBe(false);
    expect(report.message).toContain("https://code.claude.com/docs/en/setup");
    expect(report.message).not.toContain("Claude Code");
  });

  it("reports version, sign-in, billing and models from the startup handshake", async () => {
    const sdk = new FakeSdk();
    const report = await probeClaude(
      { agent_id: "claude" },
      { sdk: async () => sdk, install: fakeInstall() },
    );
    expect(report).toMatchObject({
      installed: true,
      version: "2.1.334",
      authenticated: true,
      billing: "subscription",
    });
    expect(report.message).toBeUndefined();
    expect(report.models).toEqual([
      { id: "default", name: "Default", default: true, efforts: ["low", "medium", "high"] },
      { id: "haiku", name: "Haiku", default: false, efforts: [] },
    ]);
    expect(report.capabilities?.permission_modes).toEqual([
      "ask",
      "accept_edits",
      "plan",
      "auto",
      "full_access",
    ]);
    // The handshake sends no prompt and is not persisted, and it is closed afterwards.
    const q = sdk.last;
    expect(q.prompts).toEqual([]);
    expect(q.options.persistSession).toBe(false);
    expect(q.options.pathToClaudeCodeExecutable).toBe("/opt/claude/bin/claude");
    expect(q.closed).toBe(true);
    // A probe belongs to no trusted project: the user's settings only, no MCP servers.
    expect(q.options.settingSources).toEqual(["user"]);
    expect(q.options.strictMcpConfig).toBe(true);
    // Nothing about the account but the two derived facts reaches the report.
    expect(JSON.stringify(report)).not.toMatch(/tier-sentinel|example.invalid/);
  });

  it("tells the person to sign in with claude when it is not signed in", async () => {
    const sdk = new FakeSdk();
    sdk.init = Promise.resolve(
      fakeInit({ account: { apiKeySource: "none", tokenSource: "none" } }),
    );
    const report = await probeClaude(
      { agent_id: "claude" },
      { sdk: async () => sdk, install: fakeInstall() },
    );
    expect(report.authenticated).toBe(false);
    expect(report.message).toBe(SIGN_IN_MESSAGE);
  });

  it("reports a handshake that never answers", async () => {
    const sdk = new FakeSdk();
    sdk.init = new Promise(() => {});
    const report = await probeClaude(
      { agent_id: "claude" },
      { sdk: async () => sdk, install: fakeInstall(), timeoutMs: 20 },
    );
    expect(report.installed).toBe(true);
    expect(report.message).toContain("did not start");
  });
});

describe("settings", () => {
  it("accepts path, checkpointing and setting sources", () => {
    expect(
      parseSettings({
        path: "/usr/bin/claude",
        file_checkpointing: false,
        setting_sources: ["project"],
      }),
    ).toEqual({ path: "/usr/bin/claude", fileCheckpointing: false, settingSources: ["project"] });
  });

  it("allows the project's sources only in a trusted project, and never widens", () => {
    expect(allowedSources(undefined, true)).toEqual(["user", "project", "local"]);
    expect(allowedSources(undefined, false)).toEqual(["user"]);
    expect(allowedSources(["project", "local"], true)).toEqual(["project", "local"]);
    expect(allowedSources(["project", "local"], false)).toEqual([]);
    expect(allowedSources(["user", "project"], false)).toEqual(["user"]);
    expect(allowedSources([], true)).toEqual([]);
  });

  it("refuses anything that carries a credential, and env", () => {
    for (const raw of [
      { api_key: "x" },
      { nested: { oauthToken: "x" } },
      { note: "sk-ant-api03-abc" },
      { env: { FOO: "1" } },
    ]) {
      expect(() => parseSettings(raw)).toThrow(DriverError);
    }
  });
});

describe("mappings", () => {
  it("round-trips resume tokens and refuses others", () => {
    const id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    expect(decodeToken(encodeToken(id))).toBe(id);
    expect(() => decodeToken("echo:1")).toThrow(DriverError);
  });

  it("derives sign-in and billing without keeping account details", () => {
    expect(accountState({ apiKeySource: "ANTHROPIC_API_KEY" })).toEqual({
      authenticated: true,
      billing: "metered",
    });
    expect(accountState({ apiProvider: "bedrock" })).toEqual({
      authenticated: undefined,
      billing: "metered",
    });
    expect(accountState({})).toEqual({ authenticated: false, billing: undefined });
  });

  it("chooses tool kinds and titles from the tool", () => {
    expect(toolInfo("mcp__github__create_issue", {})).toEqual({
      kind: "mcp",
      name: "github/create_issue",
      title: "github/create_issue",
    });
    expect(toolInfo("Grep", { pattern: "TODO" })).toEqual({
      kind: "search",
      name: "Grep",
      title: "Search for TODO",
    });
    expect(toolInfo("Something", undefined)).toEqual({ kind: "other", name: "Something" });
  });

  it("builds diffs and reads exit codes from failed commands", () => {
    expect(diffBlock("a.txt", "", "x\ny\n")).toEqual({
      type: "diff",
      path: "a.txt",
      unified: "--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+x\n+y\n",
      added: 2,
      removed: 0,
      truncated: false,
    });
    const body = toolResultBody(
      "Bash",
      { command: "false" },
      {
        content: "Exit code 1\nboom",
        isError: true,
        structured: undefined,
      },
    );
    expect(body.content).toEqual([
      {
        type: "terminal",
        command: "false",
        output: "Exit code 1\nboom",
        exit_code: 1,
        truncated: false,
      },
    ]);
  });

  it("maps result subtypes to stop reasons", () => {
    const r = (subtype: string, extra = {}) =>
      ({ subtype, is_error: false, stop_reason: null, errors: [], result: "", ...extra }) as never;
    expect(stopReasonOf(r("success"), false)).toEqual({ stop: "end_turn" });
    expect(stopReasonOf(r("success", { stop_reason: "refusal" }), false)).toEqual({
      stop: "refusal",
    });
    expect(stopReasonOf(r("error_max_turns"), false)).toEqual({ stop: "max_turns" });
    expect(stopReasonOf(r("error_during_execution", { errors: ["x"] }), false)).toEqual({
      stop: "error",
      error: "x",
    });
    expect(stopReasonOf(r("error_during_execution"), true)).toEqual({ stop: "interrupted" });
  });
});

describe("install", () => {
  it("parses claude --version output", () => {
    expect(parseVersion("2.1.335 (Claude Code)\n")).toBe("2.1.335");
    expect(parseVersion("nothing")).toBeUndefined();
  });

  it("finds nothing on an empty PATH", async () => {
    expect(await findOnPath("claude", "")).toBeUndefined();
  });
});
