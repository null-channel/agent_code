// Session tests: the Claude driver behind the driver SDK's in-memory harness, fed hand-written SDK
// message streams by the fake SDK (see ./fake.ts). No process, no network, no model.

import { DriverHarness, type RpcError } from "@agentcode/driver-sdk";
import type { DriverEvent, DriverOpenParams } from "@agentcode/protocol";
import type {
  CanUseTool,
  PermissionResult,
  PermissionUpdate,
} from "@anthropic-ai/claude-agent-sdk";
import { afterEach, describe, expect, it } from "vitest";
import { createClaudeDriver } from "./driver.js";
import {
  assistant,
  blockDelta,
  blockStart,
  blockStop,
  FakeSdk,
  fakeInstall,
  messageStart,
  modelUsage,
  rateLimitEvent,
  result,
  toolResult,
  uuids,
} from "./fake.js";
import { steerId } from "./history.js";
import { encodeToken } from "./token.js";

const SID = "s1";
const FIRST = "00000000-0000-4000-8000-000000000001"; // the Claude session id of a new session
const TURN1 = "00000000-0000-4000-8000-000000000002";
const TURN2 = "00000000-0000-4000-8000-000000000003";

let harness: DriverHarness | undefined;
afterEach(async () => {
  await harness?.shutdown();
  harness = undefined;
});

async function setup(open: Partial<DriverOpenParams> = {}, sdk = new FakeSdk()) {
  const driver = createClaudeDriver({
    loadSdk: async () => sdk,
    install: fakeInstall(),
    newId: uuids(),
    log: () => {},
    interruptGraceMs: 50,
  });
  harness = await DriverHarness.start(driver);
  const h = harness;
  const opened = await h.call("session/open", {
    agent_id: "claude",
    cwd: "/work",
    session_id: SID,
    ...open,
  });
  return { h, sdk, opened, q: sdk.last };
}

const events = (h: DriverHarness): DriverEvent[] => h.eventsFor(SID);
const ofType = <T extends DriverEvent["type"]>(h: DriverHarness, type: T) =>
  events(h).filter((e): e is Extract<DriverEvent, { type: T }> => e.type === type);

async function startTurn(h: DriverHarness, text = "hello") {
  await h.call("turn/start", { session_id: SID, input: [{ type: "text", text }] });
}

function canUseTool(sdk: FakeSdk): CanUseTool {
  const fn = sdk.last.options.canUseTool;
  if (fn === undefined) throw new Error("no canUseTool");
  return fn;
}

const signal = () => new AbortController().signal;

describe("open", () => {
  it("starts the installed claude in streaming mode and leaves the environment alone", async () => {
    const { h, q, opened } = await setup({
      system_prompt: "Be brief.",
      config: { permission_mode: "accept_edits" },
      mcp_servers: [
        { transport: "stdio", name: "fs", command: ["mcp-fs", "--root", "/"], env: { A: "1" } },
        { transport: "http", name: "web", url: "https://example.invalid/mcp", headers: {} },
      ],
    });
    expect(q.options.pathToClaudeCodeExecutable).toBe("/opt/claude/bin/claude");
    expect(q.options.env).toBeUndefined();
    expect(q.options.includePartialMessages).toBe(true);
    expect(q.options.sessionId).toBe(FIRST);
    expect(q.options.resume).toBeUndefined();
    expect(q.options.permissionMode).toBe("acceptEdits");
    expect(q.options.systemPrompt).toEqual({
      type: "preset",
      preset: "claude_code",
      append: "Be brief.",
    });
    expect(q.options.mcpServers).toEqual({
      fs: { type: "stdio", command: "mcp-fs", args: ["--root", "/"], env: { A: "1" } },
      web: { type: "http", url: "https://example.invalid/mcp", headers: {} },
    });
    expect(opened.resume_token).toBe(encodeToken(FIRST));
    expect(opened.capabilities).toMatchObject({
      steer: true,
      questions: true,
      usage: "per_model",
      cost: "cumulative",
    });
    expect(opened.capabilities.commands).toEqual([
      { name: "compact", description: "Summarise the conversation" },
    ]);
    expect(opened.capabilities.config.map((o) => o.key)).toEqual([
      "model",
      "effort",
      "permission_mode",
    ]);
    expect(events(h)[0]).toEqual({
      type: "ready",
      config: { permission_mode: "accept_edits" },
      resume_token: encodeToken(FIRST),
    });
  });

  it("refuses settings that carry a credential and says when claude is missing", async () => {
    const sdk = new FakeSdk();
    harness = await DriverHarness.start(
      createClaudeDriver({ loadSdk: async () => sdk, install: fakeInstall(false), log: () => {} }),
    );
    const bad = harness.call("session/open", {
      agent_id: "claude",
      cwd: "/w",
      session_id: "x",
      agent_settings: { api_key: "sk-ant-xyz" },
    });
    await expect(bad).rejects.toMatchObject({ error: { code: -32602 } });
    const missing = await harness
      .call("session/open", { agent_id: "claude", cwd: "/w", session_id: "y" })
      .catch((e: RpcError) => e);
    expect((missing as RpcError).error.data?.driver?.code).toBe("not_installed");
    expect(sdk.queries).toHaveLength(0);
  });

  it("refuses a working directory that is not absolute", async () => {
    const sdk = new FakeSdk();
    harness = await DriverHarness.start(
      createClaudeDriver({ loadSdk: async () => sdk, install: fakeInstall(), log: () => {} }),
    );
    const relative = await harness
      .call("session/open", {
        agent_id: "claude",
        cwd: "project",
        session_id: "z",
        agent_settings: { path: "./bin/claude" },
      })
      .catch((e: RpcError) => e);
    expect((relative as RpcError).error.data?.driver?.code).toBe("invalid_params");
    expect(sdk.queries).toHaveLength(0);
  });
});

describe("a turn", () => {
  it("streams text, reasoning and a command, then reports per-turn usage", async () => {
    const { h, q } = await setup();
    await startTurn(h, "list files");
    await q.waitForPrompts(1);
    expect(q.prompts[0]).toMatchObject({
      type: "user",
      uuid: TURN1,
      message: { role: "user", content: [{ type: "text", text: "list files" }] },
    });
    q.emit(
      messageStart("msg_1"),
      blockStart(0, { type: "thinking", thinking: "" }),
      blockDelta(0, { type: "thinking_delta", thinking: "Let me look." }),
      blockStop(0),
      blockStart(1, { type: "text", text: "" }),
      blockDelta(1, { type: "text_delta", text: "Listing " }),
      blockDelta(1, { type: "text_delta", text: "files." }),
      blockStop(1),
      blockStart(2, { type: "tool_use", id: "toolu_1", name: "Bash", input: {} }),
      blockDelta(2, { type: "input_json_delta", partial_json: '{"command":"ls",' }),
      blockDelta(2, { type: "input_json_delta", partial_json: '"description":"List"}' }),
      blockStop(2),
      assistant("msg_1", [{ type: "thinking", thinking: "Let me look." }]),
      assistant("msg_1", [{ type: "text", text: "Listing files." }]),
      assistant("msg_1", [
        {
          type: "tool_use",
          id: "toolu_1",
          name: "Bash",
          input: { command: "ls", description: "List" },
        },
      ]),
      toolResult("toolu_1", "a.txt\nb.txt", {
        structured: { stdout: "a.txt\nb.txt", stderr: "", interrupted: false },
      }),
      result({
        uuids: [TURN1],
        total: 0.25,
        models: {
          "claude-opus-5-5": modelUsage(1000, 200, 0.2),
          "claude-haiku-5": modelUsage(100, 10, 0.05),
        },
      }),
    );
    const done = await h.waitFor(SID, "turn_completed");
    expect(done).toMatchObject({ turn_id: TURN1, stop_reason: "end_turn" });
    const completed = ofType(h, "item_completed").map((e) => e.item);
    expect(completed[0]).toMatchObject({
      id: "msg_1:0",
      kind: "reasoning",
      text: "Let me look.",
      summarized: true,
    });
    expect(completed[1]).toMatchObject({
      id: "msg_1:1",
      kind: "agent_message",
      text: "Listing files.",
    });
    expect(completed[2]).toMatchObject({
      id: "toolu_1",
      kind: "tool_call",
      status: "completed",
      tool: { kind: "execute", name: "Bash", title: "Run `ls`" },
      content: [{ type: "terminal", command: "ls", output: "a.txt\nb.txt", exit_code: 0 }],
    });
    expect(ofType(h, "item_delta").map((e) => e.text)).toEqual([
      "Let me look.",
      "Listing ",
      "files.",
    ]);
    expect(done.usage).toMatchObject({
      tokens: { input: 1100, output: 210 },
      cost: { amount: 0.25, currency: "USD", source: "reported" },
      tool_calls: 1,
      billing: "subscription",
      context: { size: 200_000, used: 150 },
    });
    expect(done.usage?.models).toHaveLength(2);
    expect(h.violations(SID)).toEqual([]);

    // The second turn's figures are differences from the first result's running totals.
    await startTurn(h, "again");
    q.emit(
      assistant("msg_2", [{ type: "text", text: "Done." }]),
      result({
        uuids: [TURN2],
        total: 0.3,
        models: {
          "claude-opus-5-5": modelUsage(1500, 250, 0.25),
          "claude-haiku-5": modelUsage(100, 10, 0.05),
        },
      }),
    );
    await h.waitForEvent((e) => e.event.type === "turn_completed" && e.event.turn_id === TURN2);
    const usage = ofType(h, "turn_completed").at(-1)?.usage;
    expect(usage?.cost?.amount).toBeCloseTo(0.05);
    expect(usage?.tokens).toEqual({ input: 500, output: 50, cache_read: 0, cache_write: 0 });
    expect(usage?.models).toEqual([
      {
        model: "claude-opus-5-5",
        tokens: { input: 500, output: 50, cache_read: 0, cache_write: 0 },
        cost: {
          amount: expect.closeTo(0.05) as unknown as number,
          currency: "USD",
          source: "reported",
        },
      },
    ]);
  });

  it("shows edits as diffs and keeps the plan from TodoWrite", async () => {
    const { h, q } = await setup();
    await startTurn(h);
    q.emit(
      assistant("m", [
        {
          type: "tool_use",
          id: "t_todo",
          name: "TodoWrite",
          input: { todos: [{ content: "Fix it", status: "in_progress", activeForm: "Fixing" }] },
        },
        {
          type: "tool_use",
          id: "t_edit",
          name: "Edit",
          input: { file_path: "/work/a.rs", old_string: "a\nb", new_string: "a\nc" },
        },
      ]),
      toolResult("t_todo", "ok"),
      toolResult("t_edit", "ok", {
        structured: {
          filePath: "/work/a.rs",
          structuredPatch: [
            { oldStart: 3, oldLines: 2, newStart: 3, newLines: 2, lines: [" a", "-b", "+c"] },
          ],
        },
      }),
      result({ uuids: [TURN1] }),
    );
    await h.waitFor(SID, "turn_completed");
    const started = ofType(h, "item_started").map((e) => e.item);
    const edit = started.find((i) => i.id === "t_edit");
    expect(edit).toMatchObject({
      tool: { kind: "edit", title: "Edit /work/a.rs" },
      locations: [{ path: "/work/a.rs" }],
    });
    expect(edit).toMatchObject({ content: [{ type: "diff", added: 2, removed: 2 }] });
    const done = ofType(h, "item_completed").map((e) => e.item);
    expect(done.find((i) => i.id === "t_edit")).toMatchObject({
      content: [
        {
          type: "diff",
          path: "/work/a.rs",
          added: 1,
          removed: 1,
          unified: "--- a//work/a.rs\n+++ b//work/a.rs\n@@ -3,2 +3,2 @@\n a\n-b\n+c\n",
        },
      ],
    });
    expect(done.find((i) => i.kind === "plan")).toMatchObject({
      status: "completed",
      entries: [{ text: "Fix it", status: "in_progress" }],
    });
    expect(h.violations(SID)).toEqual([]);
  });

  it("nests subagent output under the Agent tool call", async () => {
    const { h, q } = await setup();
    await startTurn(h);
    q.emit(
      assistant("m1", [
        {
          type: "tool_use",
          id: "t_agent",
          name: "Agent",
          input: { description: "Explore", prompt: "look" },
        },
      ]),
      {
        type: "user",
        parent_tool_use_id: "t_agent",
        message: { role: "user", content: "look" },
        session_id: "s",
      } as never,
      assistant(
        "m2",
        [
          { type: "text", text: "Found it." },
          { type: "tool_use", id: "t_read", name: "Read", input: { file_path: "/work/x" } },
        ],
        { parent: "t_agent" },
      ),
      toolResult("t_read", "contents", { parent: "t_agent" }),
      toolResult("t_agent", [{ type: "text", text: "Report" }]),
      result({ uuids: [TURN1] }),
    );
    await h.waitFor(SID, "turn_completed");
    const all = [
      ...ofType(h, "item_started").map((e) => e.item),
      ...ofType(h, "item_completed").map((e) => e.item),
    ];
    expect(all.find((i) => i.id === "t_agent")).toMatchObject({
      tool: { kind: "subagent", title: "Explore" },
    });
    expect(all.find((i) => i.id === "m2:0")).toMatchObject({
      parent_id: "t_agent",
      text: "Found it.",
    });
    expect(all.find((i) => i.id === "t_read")).toMatchObject({
      parent_id: "t_agent",
      tool: { kind: "read" },
    });
    expect(ofType(h, "item_completed").find((e) => e.item.id === "t_agent")?.item).toMatchObject({
      content: [{ type: "text", text: "Report" }],
    });
    expect(h.violations(SID)).toEqual([]);
  });

  it("ends the turn at the result that leaves no steered prompt pending", async () => {
    const { h, q } = await setup();
    await startTurn(h, "first");
    await h.call("turn/steer", { session_id: SID, input: [{ type: "text", text: "also this" }] });
    await q.waitForPrompts(2);
    q.emit(result({ uuids: [TURN1], queued: 1 }));
    await new Promise((r) => setTimeout(r, 10));
    expect(ofType(h, "turn_completed")).toHaveLength(0);
    expect(ofType(h, "usage")).toHaveLength(1);
    expect(q.prompts[1]?.uuid).toBe(steerId(TURN1, 1));
    q.emit(result({ uuids: [steerId(TURN1, 1)] }));
    const done = await h.waitFor(SID, "turn_completed");
    expect(done.turn_id).toBe(TURN1);
  });

  it("maps rate-limit events and refusals", async () => {
    const { h, q } = await setup();
    q.emit(
      rateLimitEvent({
        status: "allowed_warning",
        rateLimitType: "five_hour",
        utilization: 0.9,
        resetsAt: 1_800_000_000,
      }),
    );
    const rl = await h.waitFor(SID, "rate_limit");
    expect(rl.info).toEqual({
      status: "warning",
      limit: "five_hour",
      used_fraction: 0.9,
      resets_at: "2027-01-15T08:00:00.000Z",
    });
  });
});

describe("requests", () => {
  it("turns canUseTool into a permission request with the SDK's suggestions", async () => {
    const { h, q, sdk } = await setup();
    await startTurn(h);
    q.emit(
      assistant("m", [
        { type: "tool_use", id: "t1", name: "Bash", input: { command: "rm -rf build" } },
      ]),
    );
    await h.waitFor(SID, "item_started");
    const suggestion: PermissionUpdate = {
      type: "addRules",
      rules: [{ toolName: "Bash", ruleContent: "rm:*" }],
      behavior: "allow",
      destination: "localSettings",
    };
    const answer = canUseTool(sdk)(
      "Bash",
      { command: "rm -rf build" },
      { signal: signal(), suggestions: [suggestion], toolUseID: "t1", requestId: "r1" },
    );
    const opened = await h.waitFor(SID, "request_opened");
    expect(opened.request).toEqual({
      id: "p-r1",
      item_id: "t1",
      liveness: "live",
      kind: "permission",
      permission: {
        title: "Run `rm -rf build`",
        description: "Tool: Bash\nCommand:\n```\nrm -rf build\n```",
        options: [
          { id: "allow", kind: "allow_once", label: "Allow" },
          { id: "always-0", kind: "allow_always", label: "Always allow Bash(rm:*)" },
          { id: "deny", kind: "deny", label: "Deny" },
        ],
      },
    });
    await h.call("request/resolve", {
      session_id: SID,
      request_id: "p-r1",
      resolution: { type: "option", option_id: "always-0" },
    });
    expect(await answer).toEqual({
      behavior: "allow",
      updatedInput: { command: "rm -rf build" },
      updatedPermissions: [suggestion],
    });
    const again = await h
      .call("request/resolve", {
        session_id: SID,
        request_id: "p-r1",
        resolution: { type: "option", option_id: "allow" },
      })
      .catch((e: RpcError) => e);
    expect((again as RpcError).error.code).toBe(-32003);
  });

  it("passes a denial note back and cancels the tool call", async () => {
    const { h, q, sdk } = await setup();
    await startTurn(h);
    q.emit(
      assistant("m", [
        {
          type: "tool_use",
          id: "t1",
          name: "Write",
          input: { file_path: "/work/x", content: "y" },
        },
      ]),
    );
    await h.waitFor(SID, "item_started");
    const answer = canUseTool(sdk)(
      "Write",
      { file_path: "/work/x", content: "y" },
      { signal: signal(), toolUseID: "t1", requestId: "r2" },
    );
    await h.waitFor(SID, "request_opened");
    await h.call("request/resolve", {
      session_id: SID,
      request_id: "p-r2",
      resolution: { type: "option", option_id: "deny", note: "Use a temp dir" },
    });
    expect(await answer).toEqual({ behavior: "deny", message: "Use a temp dir" });
    q.emit(toolResult("t1", "The user denied this", { isError: true }), result({ uuids: [TURN1] }));
    await h.waitFor(SID, "turn_completed");
    expect(ofType(h, "item_completed").find((e) => e.item.id === "t1")?.item.status).toBe(
      "cancelled",
    );
  });

  it("turns AskUserQuestion into a question request and returns the answers", async () => {
    const { h, sdk } = await setup();
    await startTurn(h);
    const input = {
      questions: [
        {
          question: "Which database?",
          header: "DB",
          multiSelect: false,
          options: [
            { label: "Postgres", description: "SQL" },
            { label: "SQLite", description: "File" },
          ],
        },
        {
          question: "Which parts?",
          header: "Parts",
          multiSelect: true,
          options: [
            { label: "API", description: "" },
            { label: "UI", description: "" },
          ],
        },
      ],
    };
    const answer: Promise<PermissionResult | null> = canUseTool(sdk)("AskUserQuestion", input, {
      signal: signal(),
      toolUseID: "tq",
      requestId: "r3",
    });
    const opened = await h.waitFor(SID, "request_opened");
    expect(opened.request).toMatchObject({
      id: "q-r3",
      kind: "question",
      question: {
        questions: [
          {
            id: "q0",
            text: "Which database?",
            header: "DB",
            multi: false,
            allow_other: true,
            options: [
              { id: "o0", label: "Postgres", description: "SQL" },
              { id: "o1", label: "SQLite", description: "File" },
            ],
          },
          { id: "q1", text: "Which parts?", multi: true },
        ],
      },
    });
    await h.call("request/resolve", {
      session_id: SID,
      request_id: "q-r3",
      resolution: {
        type: "answers",
        answers: { q0: { option_ids: ["o1"] }, q1: { option_ids: ["o0"], text: "Docs" } },
      },
    });
    expect(await answer).toEqual({
      behavior: "allow",
      updatedInput: {
        ...input,
        answers: { "Which database?": "SQLite", "Which parts?": "API, Docs" },
      },
    });
  });
});

describe("interrupt, crash and close", () => {
  it("withdraws open requests, tells Claude to stop and ends the turn interrupted", async () => {
    const { h, q, sdk } = await setup();
    await startTurn(h);
    q.emit(
      assistant("m", [
        { type: "tool_use", id: "t1", name: "Bash", input: { command: "sleep 100" } },
      ]),
    );
    await h.waitFor(SID, "item_started");
    const answer = canUseTool(sdk)(
      "Bash",
      { command: "sleep 100" },
      { signal: signal(), toolUseID: "t1", requestId: "r9" },
    );
    await h.waitFor(SID, "request_opened");
    await h.call("turn/interrupt", { session_id: SID });
    expect(q.calls).toContain("interrupt");
    expect(await answer).toMatchObject({ behavior: "deny", interrupt: true });
    q.emit(result({ uuids: [TURN1], subtype: "error_during_execution", errors: ["aborted"] }));
    const done = await h.waitFor(SID, "turn_completed");
    expect(done.stop_reason).toBe("interrupted");
    expect(ofType(h, "request_withdrawn")).toEqual([
      { type: "request_withdrawn", request_id: "p-r9" },
    ]);
    expect(ofType(h, "item_completed").find((e) => e.item.id === "t1")?.item.status).toBe(
      "cancelled",
    );
    expect(h.violations(SID)).toEqual([]);
  });

  it("ends the turn itself when Claude never answers the interrupt", async () => {
    const { h } = await setup();
    await startTurn(h);
    await h.call("turn/interrupt", { session_id: SID });
    const done = await h.waitFor(SID, "turn_completed", 1000);
    expect(done.stop_reason).toBe("interrupted");
  });

  it("reports a crash of the Claude process as fatal", async () => {
    const { h, q } = await setup();
    await startTurn(h);
    q.crash("exit code 137");
    const fatal = await h.waitFor(SID, "fatal");
    expect(fatal.error).toEqual({ code: "crashed", message: "Claude stopped: exit code 137" });
    expect(ofType(h, "turn_completed")).toHaveLength(0);
    const err = await h
      .call("turn/start", { session_id: SID, input: [{ type: "text", text: "x" }] })
      .catch((e: RpcError) => e);
    expect((err as RpcError).error.data?.driver?.code).toBe("crashed");
    await h.call("session/close", { session_id: SID });
    expect(h.violations(SID)).toEqual([]);
  });

  it("closes a running turn and stops Claude", async () => {
    const { h, q } = await setup();
    await startTurn(h);
    await h.call("session/close", { session_id: SID });
    expect(ofType(h, "turn_completed")).toMatchObject([{ stop_reason: "interrupted" }]);
    expect(q.closed).toBe(true);
    q.emit(assistant("late", [{ type: "text", text: "ignored" }]));
    await new Promise((r) => setTimeout(r, 10));
    expect(events(h).at(-1)?.type).toBe("turn_completed");
  });
});

describe("config", () => {
  it("sets model, effort and permission mode through the query", async () => {
    const { h, q } = await setup({ config: { effort: "high" } });
    expect(q.options.effort).toBe("high");
    expect(
      await h.call("session/set_config", {
        session_id: SID,
        key: "permission_mode",
        value: "plan",
      }),
    ).toEqual({ effect: "immediate" });
    await h.call("session/set_config", { session_id: SID, key: "effort", value: "low" });
    await h.call("session/set_config", { session_id: SID, key: "model", value: "haiku" });
    expect(q.calls).toEqual([
      "setPermissionMode:plan",
      'applyFlagSettings:{"effortLevel":"low"}',
      "setModel:haiku",
    ]);
    // Haiku has no effort setting, so the options changed and the effort was dropped.
    const changed = ofType(h, "config_changed");
    expect(changed).toHaveLength(1);
    expect(changed[0]?.config).toEqual({ permission_mode: "plan", model: "haiku" });
    expect(changed[0]?.capabilities?.config.map((o) => o.key)).toEqual([
      "model",
      "permission_mode",
    ]);
    const bad = await h
      .call("session/set_config", { session_id: SID, key: "temperature", value: 1 })
      .catch((e: RpcError) => e);
    expect((bad as RpcError).error).toMatchObject({ code: -32005, data: { capability: "config" } });
  });

  it("reports a mode Claude changed by itself", async () => {
    const { h, q } = await setup();
    q.emit({
      type: "system",
      subtype: "status",
      status: null,
      permissionMode: "acceptEdits",
      uuid: "u",
      session_id: "s",
    } as never);
    const changed = await h.waitFor(SID, "config_changed");
    expect(changed.config.permission_mode).toBe("accept_edits");
  });
});

describe("resume, fork and rewind", () => {
  it("resumes a session from its token, without cost for the first turn", async () => {
    const sdk = new FakeSdk();
    const id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    sdk.sessions.set(id, []);
    const { h, q, opened } = await setup({ resume: encodeToken(id) }, sdk);
    expect(q.options.resume).toBe(id);
    expect(q.options.sessionId).toBeUndefined();
    expect(opened.resume_token).toBe(encodeToken(id));
    await startTurn(h);
    q.emit(
      result({
        uuids: [FIRST],
        total: 9.5,
        models: { m: modelUsage(9000, 900, 9.5) },
        usage: { input: 10, output: 5 },
      }),
    );
    const done = await h.waitFor(SID, "turn_completed");
    expect(done.usage?.cost).toBeUndefined();
    expect(done.usage?.tokens).toEqual({ input: 10, output: 5, cache_read: 0, cache_write: 0 });
  });

  it("starts a token whose session has no transcript yet as a new session with that id", async () => {
    const id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    const { q } = await setup({ resume: encodeToken(id) });
    expect(q.options.sessionId).toBe(id);
    expect(q.options.resume).toBeUndefined();
  });

  it("forks at a turn through the transcript and rewinds by resuming before a turn", async () => {
    const sdk = new FakeSdk();
    const { h, q } = await setup({}, sdk);
    const { entry } = await import("./fake.js");
    sdk.sessions.set(FIRST, [
      entry(TURN1, "user", "first"),
      entry("a1", "assistant", [{ type: "text", text: "ok" }]),
      entry("u-tool", "user", [{ type: "tool_result", tool_use_id: "t", content: "" }]),
      entry("a2", "assistant", [{ type: "text", text: "done" }]),
      entry(TURN2, "user", [{ type: "text", text: "second" }]),
      entry("a3", "assistant", [{ type: "text", text: "ok" }]),
    ]);
    const fork = await h.call("session/fork", { session_id: SID, turn_id: TURN1 });
    expect(fork.resume_token).toBe(encodeToken("99999999-9999-4999-8999-999999999999"));
    expect(sdk.forks).toEqual([{ id: FIRST, options: { dir: "/work", upToMessageId: "a2" } }]);

    await h.call("session/rewind", { session_id: SID, turn_id: TURN2 });
    expect(q.calls).toContain(`rewindFiles:${TURN2}`);
    expect(q.closed).toBe(true);
    const restarted = sdk.last;
    expect(restarted).not.toBe(q);
    expect(restarted.options).toMatchObject({ resume: FIRST, resumeSessionAt: "a2" });

    const first = await h
      .call("session/rewind", { session_id: SID, turn_id: TURN1 })
      .catch((e: RpcError) => e);
    expect((first as RpcError).error.code).toBe(-32007);
    const unknown = await h
      .call("session/fork", { session_id: SID, turn_id: "nope" })
      .catch((e: RpcError) => e);
    expect((unknown as RpcError).error.code).toBe(-32003);
  });
});
