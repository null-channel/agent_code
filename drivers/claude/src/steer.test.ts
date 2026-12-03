// Steered prompts: their output belongs to the turn they were steered into, never to the next
// one, and a fork at a steered turn keeps the steered part. Hand-written SDK messages from the
// fake SDK (./fake.ts); no process, no network, no model.

import { DriverHarness } from "@agentcode/driver-sdk";
import type { DriverEvent } from "@agentcode/protocol";
import { afterEach, describe, expect, it } from "vitest";
import { createClaudeDriver } from "./driver.js";
import { assistant, entry, FakeSdk, fakeInstall, result, uuids } from "./fake.js";
import { steerId } from "./history.js";

const SID = "s1";
const FIRST = "00000000-0000-4000-8000-000000000001"; // the Claude session id
const TURN1 = "00000000-0000-4000-8000-000000000002";
const TURN2 = "00000000-0000-4000-8000-000000000003";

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
const tick = () => new Promise((r) => setTimeout(r, 10));

async function say(h: DriverHarness, method: "turn/start" | "turn/steer", text: string) {
  await h.call(method, { session_id: SID, input: [{ type: "text", text }] });
}

/** The agent message texts each turn holds, by turn id. */
function textsByTurn(h: DriverHarness): Record<string, string[]> {
  const out: Record<string, string[]> = {};
  let turn = "(none)";
  for (const e of events(h)) {
    if (e.type === "turn_started") turn = e.turn_id;
    else if (e.type === "turn_completed") turn = "(none)";
    else if (e.type === "item_completed" && e.item.kind === "agent_message") {
      const texts = out[turn] ?? [];
      texts.push(e.item.text);
      out[turn] = texts;
    }
  }
  return out;
}

describe("a steered prompt", () => {
  it("keeps the turn open when the result comes before Claude read the steer", async () => {
    const { h, q } = await setup();
    await say(h, "turn/start", "first");
    await say(h, "turn/steer", "also this");
    const steer = steerId(TURN1, 1);
    // Claude finished the first prompt before it read the steer: nothing is queued yet.
    q.emit(assistant("m1", [{ type: "text", text: "first reply" }], { prompt: TURN1 }));
    q.emit(result({ uuids: [TURN1], queued: 0 }));
    await tick();
    expect(events(h).some((e) => e.type === "turn_completed")).toBe(false);
    q.emit(assistant("m2", [{ type: "text", text: "steer reply" }], { prompt: steer }));
    q.emit(result({ uuids: [steer] }));
    const done = await h.waitFor(SID, "turn_completed");
    expect(done.turn_id).toBe(TURN1);
    expect(textsByTurn(h)).toEqual({ [TURN1]: ["first reply", "steer reply"] });
    expect(h.violations(SID)).toEqual([]);
  });

  it("does not show a steer's late output in the next turn after an interrupt", async () => {
    const { h, q, sdk } = await setup();
    await say(h, "turn/start", "first");
    await say(h, "turn/steer", "also this");
    const steer = steerId(TURN1, 1);
    await h.call("turn/interrupt", { session_id: SID });
    q.emit(result({ uuids: [TURN1], subtype: "error_during_execution", errors: ["aborted"] }));
    await h.waitFor(SID, "turn_completed");
    await say(h, "turn/start", "second");
    // Claude goes on to answer the steer of the turn that ended.
    q.emit(assistant("late", [{ type: "text", text: "steer reply" }], { prompt: steer }));
    // Asked right away: the bridge maps what Claude sent before the call first.
    const fn = sdk.last.options.canUseTool;
    if (fn === undefined) throw new Error("no canUseTool");
    const refused = await fn(
      "Bash",
      { command: "rm -rf build" },
      { signal: new AbortController().signal, toolUseID: "late-tool", requestId: "late" },
    );
    expect(refused).toMatchObject({ behavior: "deny" });
    q.emit(result({ uuids: [steer] }));
    await tick();
    expect(events(h).filter((e) => e.type === "turn_completed")).toHaveLength(1);
    q.emit(assistant("m2", [{ type: "text", text: "second reply" }], { prompt: TURN2 }));
    q.emit(result({ uuids: [TURN2] }));
    await h.waitForEvent((e) => e.event.type === "turn_completed" && e.event.turn_id === TURN2);
    expect(textsByTurn(h)).toEqual({ [TURN2]: ["second reply"] });
    expect(events(h).some((e) => e.type === "request_opened")).toBe(false);
    expect(h.violations(SID)).toEqual([]);
  });
});

describe("fork at a steered turn", () => {
  it("keeps the turn's steered prompt and what answered it", async () => {
    const { h, sdk } = await setup();
    sdk.sessions.set(FIRST, [
      entry(TURN1, "user", "first"),
      entry("a1", "assistant", [{ type: "text", text: "ok" }]),
      entry(steerId(TURN1, 1), "user", [{ type: "text", text: "also this" }]),
      entry("a2", "assistant", [{ type: "text", text: "done too" }]),
      entry(TURN2, "user", [{ type: "text", text: "second" }]),
      entry("a3", "assistant", [{ type: "text", text: "ok" }]),
    ]);
    await h.call("session/fork", { session_id: SID, turn_id: TURN1 });
    expect(sdk.forks).toEqual([{ id: FIRST, options: { dir: "/work", upToMessageId: "a2" } }]);
  });

  it("gives steered prompts stable UUID-shaped ids", () => {
    const id = steerId(TURN1, 1);
    expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-8[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    expect(steerId(TURN1, 1)).toBe(id);
    expect(steerId(TURN1, 2)).not.toBe(id);
    expect(steerId(TURN2, 1)).not.toBe(id);
  });
});
