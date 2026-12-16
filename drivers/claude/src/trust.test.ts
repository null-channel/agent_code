// Which Claude Code settings a session loads, by the project's trust (`project_trusted` in
// `session/open`). The SDK is the hand-written fake in ./fake.ts: no Claude process starts.

import { DriverHarness } from "@agentcode/driver-sdk";
import type { DriverOpenParams } from "@agentcode/protocol";
import { afterEach, describe, expect, it } from "vitest";
import { createClaudeDriver } from "./driver.js";
import { FakeSdk, fakeInstall, uuids } from "./fake.js";
import { supportsVerbatimPrompts } from "./questions.js";
import { encodeToken } from "./token.js";

/** A Claude session id with a transcript, so opening its token resumes it. */
const RESUMED = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

let harness: DriverHarness | undefined;
let sdk = new FakeSdk();
afterEach(async () => {
  await harness?.shutdown();
  harness = undefined;
});

async function open(params: Partial<DriverOpenParams>, sid = "s1") {
  if (harness === undefined) {
    sdk = new FakeSdk();
    sdk.sessions.set(RESUMED, []);
    const driver = createClaudeDriver({
      loadSdk: async () => sdk,
      install: fakeInstall(),
      newId: uuids(),
      log: () => {},
    });
    harness = await DriverHarness.start(driver);
  }
  await harness.call("session/open", {
    agent_id: "claude",
    cwd: "/work",
    session_id: sid,
    ...params,
  });
  return sdk.last.options;
}

describe("project trust", () => {
  it("loads only the user's settings and no Claude MCP servers in an untrusted project", async () => {
    for (const params of [{}, { project_trusted: false }]) {
      await harness?.shutdown();
      harness = undefined;
      const options = await open(params);
      expect(options.settingSources).toEqual(["user"]);
      expect(options.strictMcpConfig).toBe(true);
    }
  });

  it("loads every source, as Claude does, in a trusted project", async () => {
    const options = await open({ project_trusted: true });
    expect(options.settingSources).toEqual(["user", "project", "local"]);
    expect(options.strictMcpConfig).toBeUndefined();
  });

  it("passes agentcode's MCP servers either way", async () => {
    const options = await open({
      mcp_servers: [{ transport: "stdio", name: "fs", command: ["mcp-fs"], env: {} }],
    });
    expect(Object.keys(options.mcpServers ?? {})).toEqual(["fs"]);
  });

  it("lets an agent's setting_sources narrow the sources but never widen them", async () => {
    const narrow = { agent_settings: { setting_sources: ["project"] } };
    expect((await open({ ...narrow, project_trusted: true }, "a")).settingSources).toEqual([
      "project",
    ]);
    expect((await open({ ...narrow, project_trusted: false }, "b")).settingSources).toEqual([]);
    const wide = { agent_settings: { setting_sources: ["user", "project", "local"] } };
    expect((await open({ ...wide, project_trusted: false }, "c")).settingSources).toEqual(["user"]);
  });

  it("follows the trust of each open, resumed sessions included", async () => {
    const id = RESUMED;
    const trusted = await open({ project_trusted: true, resume: encodeToken(id) }, "a");
    expect(trusted.resume).toBe(id);
    expect(trusted.settingSources).toEqual(["user", "project", "local"]);
    const revoked = await open({ project_trusted: false, resume: encodeToken(id) }, "b");
    expect(revoked.resume).toBe(id);
    expect(revoked.settingSources).toEqual(["user"]);
    expect(revoked.strictMcpConfig).toBe(true);
  });
});

describe("Questions", () => {
  it("requires a CLI that can disable implicit file expansion", () => {
    expect(supportsVerbatimPrompts(undefined)).toBe(false);
    expect(supportsVerbatimPrompts("2.1.247")).toBe(false);
    expect(supportsVerbatimPrompts("2.1.248")).toBe(true);
    expect(supportsVerbatimPrompts("2.2.0")).toBe(true);
  });
  it("disables tool use and implicit file and command expansion even on resume", async () => {
    for (const resume of [undefined, encodeToken(RESUMED)]) {
      const options = await open(
        {
          ...(resume ? { resume } : {}),
          config: { permission_mode: "questions" },
          project_trusted: true,
          system_prompt: "Do project work",
          mcp_servers: [{ transport: "stdio", name: "fs", command: ["mcp-fs"], env: {} }],
        },
        resume ? "second" : "first",
      );
      expect(options).toMatchObject({
        tools: [],
        skills: [],
        settingSources: [],
        strictMcpConfig: true,
        settings: { disableAllHooks: true, autoMemoryEnabled: false },
        verbatimPrompts: true,
        permissionMode: "dontAsk",
        enableFileCheckpointing: false,
        allowDangerouslySkipPermissions: false,
      });
      expect(options.mcpServers).toEqual({});
      expect(options.systemPrompt).not.toContain("Do project work");
      expect(
        await options.canUseTool?.(
          "Read",
          { file_path: "/secret" },
          {
            signal: new AbortController().signal,
            toolUseID: "attempt",
            requestId: "attempt",
          },
        ),
      ).toMatchObject({ behavior: "deny" });
    }
  });
});
