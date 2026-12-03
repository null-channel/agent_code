// Edge cases around the end of a turn: late stream events, requests that outlive a turn, and
// question answers in the shape the AskUserQuestion tool takes. Hand-written SDK messages from
// the fake SDK (./fake.ts); no process, no network, no model.

import { DriverHarness } from "@agentcode/driver-sdk";
import type { DriverEvent } from "@agentcode/protocol";
import type { CanUseTool, PermissionResult } from "@anthropic-ai/claude-agent-sdk";
import { afterEach, describe, expect, it } from "vitest";
import { createClaudeDriver } from "./driver.js";
import {
  blockDelta,
  blockStart,
  blockStop,
  FakeSdk,
  fakeInstall,
  messageStart,
  uuids,
} from "./fake.js";

const SID = "s1";

let harness: DriverHarness | undefined;
afterEach(async () => {
  await harness?.shutdown();
  harness = undefined;
});

async function setup() {
  const sdk = new FakeSdk();
  const driver = createClaudeDriver({
    loadSdk: async () => sdk,
    install: fakeInstall(),
    newId: uuids(),
    log: () => {},
    interruptGraceMs: 20,
  });
  harness = await DriverHarness.start(driver);
  const h = harness;
  await h.call("session/open", { agent_id: "claude", cwd: "/work", session_id: SID });
  return { h, sdk, q: sdk.last };
}

const events = (h: DriverHarness): DriverEvent[] => h.eventsFor(SID);

function canUseTool(sdk: FakeSdk): CanUseTool {
  const fn = sdk.last.options.canUseTool;
  if (fn === undefined) throw new Error("no canUseTool");
  return fn;
}

async function startTurn(h: DriverHarness, text = "hello") {
  await h.call("turn/start", { session_id: SID, input: [{ type: "text", text }] });
}

const tick = () => new Promise((r) => setTimeout(r, 10));

describe("after the turn ended without Claude's result", () => {
  it("ignores late stream events for items the turn already cancelled", async () => {
    const { h, q } = await setup();
    await startTurn(h);
    q.emit(messageStart("m1"), blockStart(0, { type: "text", text: "" }));
    await h.waitFor(SID, "item_started");
    await h.call("turn/interrupt", { session_id: SID });
    await h.waitFor(SID, "turn_completed", 1000);
    // Claude keeps streaming the block the turn cancelled.
    q.emit(blockDelta(0, { type: "text_delta", text: "late" }), blockStop(0));
    await tick();
    expect(events(h).some((e) => e.type === "fatal")).toBe(false);
    await startTurn(h, "again");
    expect(h.violations(SID)).toEqual([]);
  });

  it("answers a request opened after the interrupt when the turn ends", async () => {
    const { h, sdk } = await setup();
    await startTurn(h);
    await h.call("turn/interrupt", { session_id: SID });
    const answer = canUseTool(sdk)(
      "Bash",
      { command: "ls" },
      { signal: new AbortController().signal, toolUseID: "t1", requestId: "r1" },
    );
    await h.waitFor(SID, "request_opened");
    await h.waitFor(SID, "turn_completed", 1000);
    const settled = await Promise.race([answer, tick().then(() => "pending" as const)]);
    expect(settled).toMatchObject({ behavior: "deny" });
    expect(h.violations(SID)).toEqual([]);
  });
});

describe("requests", () => {
  it("does not open a request whose signal was already aborted", async () => {
    const { h, sdk } = await setup();
    await startTurn(h);
    const abort = new AbortController();
    abort.abort();
    const answer = await canUseTool(sdk)(
      "Bash",
      { command: "ls" },
      { signal: abort.signal, toolUseID: "t1", requestId: "r1" },
    );
    expect(answer).toMatchObject({ behavior: "deny" });
    expect(events(h).some((e) => e.type === "request_opened")).toBe(false);
  });

  it("answers a multi-select question with one comma-separated string", async () => {
    const { h, sdk } = await setup();
    await startTurn(h);
    const input = {
      questions: [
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
      signal: new AbortController().signal,
      toolUseID: "tq",
      requestId: "r2",
    });
    await h.waitFor(SID, "request_opened");
    await h.call("request/resolve", {
      session_id: SID,
      request_id: "q-r2",
      resolution: {
        type: "answers",
        answers: { q0: { option_ids: ["o0", "o1"], text: "Docs" } },
      },
    });
    expect(await answer).toEqual({
      behavior: "allow",
      updatedInput: { ...input, answers: { "Which parts?": "API, UI, Docs" } },
    });
  });
});
