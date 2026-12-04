// Session titles: Claude Code's own title passed on as one `session_title`, read with
// `getSessionInfo` from the fake SDK (hand-written answers, see ./fake.ts); a person's title
// passed to Claude as `Options.title`. No process, no network, no model.

import { DriverHarness } from "@agentcode/driver-sdk";
import type { DriverEvent, DriverOpenParams } from "@agentcode/protocol";
import type { SDKSessionInfo } from "@anthropic-ai/claude-agent-sdk";
import { afterEach, describe, expect, it } from "vitest";
import { createClaudeDriver } from "./driver.js";
import { type FakeQuery, FakeSdk, fakeInstall, result, uuids } from "./fake.js";
import { harnessTitle } from "./title.js";
import { encodeToken } from "./token.js";

const SID = "s1";
const FIRST = "00000000-0000-4000-8000-000000000001"; // the Claude session id of a new session
const TURN1 = "00000000-0000-4000-8000-000000000002";
const TURN2 = "00000000-0000-4000-8000-000000000003";
const TURN3 = "00000000-0000-4000-8000-000000000004";
const PROMPT = "Fix the flaky login test in auth.spec.ts";
/** Looks after the first turn: at once, then after 20, 40 and 80 ms (140 ms in all). */
const DELAYS = [20, 40, 80];
const LOOKS = DELAYS.length + 1;

let harness: DriverHarness | undefined;
afterEach(async () => {
  await harness?.shutdown();
  harness = undefined;
});

async function setup(open: Partial<DriverOpenParams> = {}, sdk = new FakeSdk(), delays = DELAYS) {
  const logs: string[] = [];
  const driver = createClaudeDriver({
    loadSdk: async () => sdk,
    install: fakeInstall(),
    newId: uuids(),
    log: (m) => logs.push(m),
    titleDelaysMs: delays,
  });
  harness = await DriverHarness.start(driver);
  const h = harness;
  await h.call("session/open", { agent_id: "claude", cwd: "/work", session_id: SID, ...open });
  return { h, sdk, q: sdk.last, logs };
}

const titles = (h: DriverHarness) =>
  h.eventsFor(SID).filter((e): e is Extract<DriverEvent, { type: "session_title" }> => {
    return e.type === "session_title";
  });

/** `getSessionInfo` calls for the session's transcript. */
const looks = (sdk: FakeSdk) => sdk.infoCalls.filter((c) => c.id === FIRST).length;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function until(cond: () => boolean, ms = 2000): Promise<void> {
  const end = Date.now() + ms;
  while (!cond()) {
    if (Date.now() > end) throw new Error("condition not met in time");
    await sleep(2);
  }
}

/** Runs a turn to its result. `uuid` is the turn's prompt id. */
async function turn(h: DriverHarness, q: FakeQuery, uuid: string, text = PROMPT) {
  const before = h.eventsFor(SID).filter((e) => e.type === "turn_completed").length;
  await h.call("turn/start", { session_id: SID, input: [{ type: "text", text }] });
  q.emit(result({ uuids: [uuid] }));
  await until(() => h.eventsFor(SID).filter((e) => e.type === "turn_completed").length > before);
}

function info(sdk: FakeSdk, i: Partial<SDKSessionInfo>): void {
  sdk.info.set(FIRST, i);
}

describe("Claude Code's title", () => {
  it("is passed on once, without usage, when it is there after the first turn", async () => {
    const { h, sdk, q } = await setup();
    expect(q.options.title).toBeUndefined();
    info(sdk, { summary: "Fix flaky login test", firstPrompt: PROMPT });
    await turn(h, q, TURN1);
    const t = await h.waitFor(SID, "session_title");
    expect(t).toEqual({ type: "session_title", title: "Fix flaky login test" });
    expect(sdk.infoCalls).toEqual([{ id: FIRST, options: { dir: "/work" } }]);
    // Later turns look no more and send nothing more.
    await turn(h, q, TURN2, "and the logout one");
    await sleep(200);
    expect(looks(sdk)).toBe(1);
    expect(titles(h)).toHaveLength(1);
    expect(h.violations(SID)).toEqual([]);
  });

  it("is passed on when it appears late, and the looks stop there", async () => {
    const { h, sdk, q } = await setup({}, new FakeSdk(), [50, 100, 200]);
    await turn(h, q, TURN1);
    await until(() => looks(sdk) >= 2);
    expect(titles(h)).toEqual([]);
    info(sdk, { summary: "Login test flakiness", firstPrompt: PROMPT });
    await h.waitFor(SID, "session_title");
    const seen = looks(sdk);
    expect(seen).toBeLessThanOrEqual(LOOKS);
    await sleep(200);
    expect(looks(sdk)).toBe(seen);
    expect(titles(h).map((t) => t.title)).toEqual(["Login test flakiness"]);
  });

  it("is looked for a bounded number of times, once more after the second turn, then never", async () => {
    const { h, sdk, q } = await setup();
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === LOOKS);
    await sleep(150);
    expect(looks(sdk)).toBe(LOOKS);
    await turn(h, q, TURN2, "second");
    await until(() => looks(sdk) === LOOKS + 1);
    await turn(h, q, TURN3, "third");
    await sleep(200);
    expect(looks(sdk)).toBe(LOOKS + 1);
    expect(titles(h)).toEqual([]);
  });

  it("comes once more after the second turn when the first turn's looks found none", async () => {
    const { h, sdk, q } = await setup();
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === LOOKS);
    info(sdk, { summary: "Login flake", firstPrompt: PROMPT });
    await turn(h, q, TURN2, "second");
    const t = await h.waitFor(SID, "session_title");
    expect(t.title).toBe("Login flake");
  });

  it("the second turn's end cuts a long pause short for the last look", async () => {
    const { h, sdk, q } = await setup({}, new FakeSdk(), [60_000]);
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === 1);
    info(sdk, { summary: "Login flake", firstPrompt: PROMPT });
    await turn(h, q, TURN2, "second");
    const t = await h.waitFor(SID, "session_title");
    expect(t.title).toBe("Login flake");
    expect(looks(sdk)).toBe(2);
  });

  it("is not the first prompt: summary equal to it, its first line, or a cut of it", async () => {
    const { h, sdk, q } = await setup({}, new FakeSdk(), [50, 100, 200, 400]);
    info(sdk, { summary: PROMPT, firstPrompt: PROMPT });
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === 1);
    info(sdk, { summary: "Fix the flaky login…", firstPrompt: PROMPT });
    await until(() => looks(sdk) === 2);
    // No `firstPrompt`: the text the bridge sent is the reference.
    info(sdk, { summary: "Fix the flaky login test in auth.spec.ts" });
    await until(() => looks(sdk) === 3);
    expect(titles(h)).toEqual([]);
    info(sdk, { summary: "Flaky login test", firstPrompt: PROMPT });
    expect((await h.waitFor(SID, "session_title")).title).toBe("Flaky login test");
  });

  it("is never passed on when the session has a custom title", async () => {
    const { h, sdk, q } = await setup();
    info(sdk, { summary: "Renamed by hand", customTitle: "Renamed by hand", firstPrompt: PROMPT });
    await turn(h, q, TURN1);
    await sleep(250);
    expect(looks(sdk)).toBe(1);
    expect(titles(h)).toEqual([]);
  });

  it("survives failed reads quietly", async () => {
    const sdk = new FakeSdk();
    sdk.infoFailures = 2;
    const { h, q, logs } = await setup({}, sdk);
    info(sdk, { summary: "Login flake", firstPrompt: PROMPT });
    await turn(h, q, TURN1);
    expect((await h.waitFor(SID, "session_title")).title).toBe("Login flake");
    expect(logs.filter((l) => l.includes("title"))).toHaveLength(2);
    expect(h.eventsFor(SID).some((e) => e.type === "fatal")).toBe(false);
    expect(h.violations(SID)).toEqual([]);
  });

  it("stops being looked for when the session closes while waiting", async () => {
    const { h, sdk, q } = await setup({}, new FakeSdk(), [100, 100]);
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === 1);
    await h.call("session/close", { session_id: SID });
    info(sdk, { summary: "Too late", firstPrompt: PROMPT });
    await sleep(300);
    expect(looks(sdk)).toBe(1);
    expect(titles(h)).toEqual([]);
  });

  it("is not looked for when a running first turn is closed", async () => {
    const { h, sdk } = await setup();
    await h.call("turn/start", { session_id: SID, input: [{ type: "text", text: PROMPT }] });
    info(sdk, { summary: "Login flake", firstPrompt: PROMPT });
    await h.call("session/close", { session_id: SID });
    await sleep(100);
    expect(looks(sdk)).toBe(0);
    expect(titles(h)).toEqual([]);
  });

  it("is not looked for in a resumed session", async () => {
    const sdk = new FakeSdk();
    const id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    sdk.sessions.set(id, []);
    sdk.info.set(id, { summary: "An old title", firstPrompt: "old" });
    const { h, q } = await setup({ resume: encodeToken(id), title: "Mine" }, sdk);
    // Claude's persisted title wins on a resume, so `Options.title` is not sent either.
    expect(q.options.title).toBeUndefined();
    const opening = sdk.infoCalls.length; // the open's own check for a transcript
    await h.call("turn/start", { session_id: SID, input: [{ type: "text", text: "go on" }] });
    q.emit(result({ uuids: ["00000000-0000-4000-8000-000000000001"] }));
    await h.waitFor(SID, "turn_completed");
    await sleep(200);
    expect(sdk.infoCalls).toHaveLength(opening);
    expect(titles(h)).toEqual([]);
  });
});

describe("a session opened with a title", () => {
  it("gives Claude the title as `Options.title` and sends no session_title", async () => {
    const { h, sdk, q } = await setup({ title: "Refactor the parser" });
    expect(q.options.title).toBe("Refactor the parser");
    expect(q.options.sessionId).toBe(FIRST);
    info(sdk, { summary: "Refactor the parser", customTitle: "Refactor the parser" });
    await turn(h, q, TURN1);
    await sleep(200);
    expect(looks(sdk)).toBe(0);
    expect(titles(h)).toEqual([]);
  });

  it("treats a blank title as none", async () => {
    const { h, sdk, q } = await setup({ title: "  " });
    expect(q.options.title).toBeUndefined();
    info(sdk, { summary: "Login flake", firstPrompt: PROMPT });
    await turn(h, q, TURN1);
    expect((await h.waitFor(SID, "session_title")).title).toBe("Login flake");
  });
});

describe("harnessTitle", () => {
  const base = { sessionId: FIRST, lastModified: 0 };

  it("reads Claude Code's title", () => {
    expect(harnessTitle({ ...base, summary: "  Login flake " }, PROMPT)).toBe("Login flake");
  });

  it("is not there yet without a summary or a session", () => {
    expect(harnessTitle(undefined, PROMPT)).toBeUndefined();
    expect(harnessTitle({ ...base, summary: " " }, PROMPT)).toBeUndefined();
  });

  it("is never there with a custom title", () => {
    expect(harnessTitle({ ...base, summary: "x", customTitle: "x" }, PROMPT)).toBeNull();
  });

  it("is not the prompt, collapsed, first line or cut with an ellipsis", () => {
    const sent = "Fix the login test\n\nIt fails   on CI about once a day.";
    for (const summary of [
      "Fix the login test It fails on CI about once a day.",
      "Fix the login test",
      "Fix the login test It fails...",
      "Fix the login…",
    ]) {
      expect(harnessTitle({ ...base, summary }, sent), summary).toBeUndefined();
    }
    // A title that merely starts like the prompt, with no ellipsis, is a title.
    expect(harnessTitle({ ...base, summary: "Fix the login" }, sent)).toBe("Fix the login");
  });

  it("checks the SDK's firstPrompt as well as the text sent", () => {
    const i = { ...base, summary: "Hello there", firstPrompt: "Hello there" };
    expect(harnessTitle(i, undefined)).toBeUndefined();
  });
});
