// Session titles: Claude Code's title passed on as one `session_title`, read with
// `getSessionInfo` from the fake SDK, which builds its answer from what the test says the
// transcript holds the way the SDK 0.3.334 does (see `sessionInfo` in ./fake.ts); a person's
// title passed to Claude as `Options.title`. No process, no network, no model.

import { DriverHarness } from "@agentcode/driver-sdk";
import type { DriverEvent, DriverOpenParams } from "@agentcode/protocol";
import { afterEach, describe, expect, it } from "vitest";
import { createClaudeDriver } from "./driver.js";
import {
  type FakeQuery,
  FakeSdk,
  fakeInstall,
  result,
  sessionInfo,
  type TranscriptFacts,
  uuids,
} from "./fake.js";
import { harnessTitle } from "./title.js";
import { encodeToken } from "./token.js";

const SID = "s1";
const FIRST = "00000000-0000-4000-8000-000000000001"; // the Claude session id of a new session
const TURN1 = "00000000-0000-4000-8000-000000000002";
const TURN2 = "00000000-0000-4000-8000-000000000003";
const TURN3 = "00000000-0000-4000-8000-000000000004";
const PROMPT = "Fix the flaky login test in auth.spec.ts";
const SECOND = "Now do the logout test too";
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

/** Starts a turn and waits until Claude has its prompt. */
async function send(h: DriverHarness, q: FakeQuery, text: string) {
  const n = q.prompts.length;
  await h.call("turn/start", { session_id: SID, input: [{ type: "text", text }] });
  await q.waitForPrompts(n + 1);
}

/** Ends the running turn with its result. `uuid` is the turn's prompt id. */
async function finish(h: DriverHarness, q: FakeQuery, uuid: string) {
  const before = h.eventsFor(SID).filter((e) => e.type === "turn_completed").length;
  q.emit(result({ uuids: [uuid] }));
  await until(() => h.eventsFor(SID).filter((e) => e.type === "turn_completed").length > before);
}

/** Runs a turn to its result. */
async function turn(h: DriverHarness, q: FakeQuery, uuid: string, text = PROMPT) {
  await send(h, q, text);
  await finish(h, q, uuid);
}

/** What Claude Code has written to the new session's transcript besides the prompts sent. */
function transcript(sdk: FakeSdk, facts: TranscriptFacts): void {
  sdk.transcripts.set(FIRST, facts);
}

describe("Claude Code's title", () => {
  it("is passed on once, without usage, when it is there after the first turn", async () => {
    const { h, sdk, q } = await setup();
    expect(q.options.title).toBeUndefined();
    transcript(sdk, { aiTitle: "Fix flaky login test" });
    await turn(h, q, TURN1);
    const t = await h.waitFor(SID, "session_title");
    expect(t).toEqual({ type: "session_title", title: "Fix flaky login test" });
    expect(sdk.infoCalls).toEqual([{ id: FIRST, options: { dir: "/work" } }]);
    // Later turns look no more and send nothing more.
    await turn(h, q, TURN2, SECOND);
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
    transcript(sdk, { aiTitle: "  Login test flakiness " });
    await h.waitFor(SID, "session_title");
    const seen = looks(sdk);
    expect(seen).toBeLessThanOrEqual(LOOKS);
    await sleep(200);
    expect(looks(sdk)).toBe(seen);
    expect(titles(h).map((t) => t.title)).toEqual(["Login test flakiness"]);
  });

  it("is looked for a bounded number of times, once more after turn two, then never", async () => {
    const { h, sdk, q } = await setup();
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === LOOKS);
    await sleep(150);
    expect(looks(sdk)).toBe(LOOKS);
    await turn(h, q, TURN2, SECOND);
    await until(() => looks(sdk) === LOOKS + 1);
    await turn(h, q, TURN3, "third");
    await sleep(200);
    expect(looks(sdk)).toBe(LOOKS + 1);
    expect(titles(h)).toEqual([]);
  });

  it("is never the second prompt when the second turn ends with no title", async () => {
    const { h, sdk, q } = await setup();
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === LOOKS);
    await turn(h, q, TURN2, SECOND);
    await until(() => looks(sdk) === LOOKS + 1);
    // What that last look read: the SDK's summary is the second prompt.
    expect((await sdk.getSessionInfo(FIRST))?.summary).toBe(SECOND);
    await sleep(50);
    expect(titles(h)).toEqual([]);
  });

  it("is never the second prompt sent while the first turn's looks pause", async () => {
    const { h, sdk, q } = await setup({}, new FakeSdk(), [50, 100, 200]);
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === 1);
    await send(h, q, SECOND);
    // The looks go on reading the second prompt as the summary, and send nothing.
    await until(() => looks(sdk) === 3 || titles(h).length > 0);
    expect(titles(h)).toEqual([]);
    transcript(sdk, { aiTitle: "Login and logout tests" });
    expect((await h.waitFor(SID, "session_title")).title).toBe("Login and logout tests");
    expect(titles(h)).toHaveLength(1);
  });

  it("comes once more after the second turn when the first turn's looks found none", async () => {
    const { h, sdk, q } = await setup();
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === LOOKS);
    transcript(sdk, { aiTitle: "Login flake" });
    await turn(h, q, TURN2, SECOND);
    const t = await h.waitFor(SID, "session_title");
    expect(t.title).toBe("Login flake");
    expect(looks(sdk)).toBe(LOOKS + 1);
  });

  it("the second turn's end cuts a long pause short for the last look", async () => {
    const { h, sdk, q } = await setup({}, new FakeSdk(), [60_000]);
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === 1);
    transcript(sdk, { aiTitle: "Login flake" });
    await turn(h, q, TURN2, SECOND);
    const t = await h.waitFor(SID, "session_title");
    expect(t.title).toBe("Login flake");
    expect(looks(sdk)).toBe(2);
  });

  it("passes on a rename made in Claude Code, ahead of its generated title", async () => {
    const { h, sdk, q } = await setup();
    transcript(sdk, { customTitle: "Renamed by hand", aiTitle: "Fix flaky login test" });
    await turn(h, q, TURN1);
    expect((await h.waitFor(SID, "session_title")).title).toBe("Renamed by hand");
    await sleep(200);
    expect(looks(sdk)).toBe(1);
    expect(titles(h)).toHaveLength(1);
  });

  it("is not there while the custom title is blank", async () => {
    const { h, sdk, q } = await setup();
    // The SDK keeps a blank custom title ahead of the generated one.
    transcript(sdk, { customTitle: "   ", aiTitle: "Hidden" });
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === LOOKS);
    await sleep(50);
    expect(titles(h)).toEqual([]);
  });

  it("survives failed reads quietly", async () => {
    const sdk = new FakeSdk();
    sdk.infoFailures = 2;
    const { h, q, logs } = await setup({}, sdk);
    transcript(sdk, { aiTitle: "Login flake" });
    await turn(h, q, TURN1);
    expect((await h.waitFor(SID, "session_title")).title).toBe("Login flake");
    expect(looks(sdk)).toBe(3);
    expect(logs.filter((l) => l.includes("title"))).toHaveLength(2);
    expect(h.eventsFor(SID).some((e) => e.type === "fatal")).toBe(false);
    expect(h.violations(SID)).toEqual([]);
  });

  it("stops being looked for when the session closes while waiting", async () => {
    const { h, sdk, q } = await setup({}, new FakeSdk(), [100, 100]);
    await turn(h, q, TURN1);
    await until(() => looks(sdk) === 1);
    await h.call("session/close", { session_id: SID });
    transcript(sdk, { aiTitle: "Too late" });
    await sleep(300);
    expect(looks(sdk)).toBe(1);
    expect(titles(h)).toEqual([]);
  });

  it("is not looked for when a running first turn is closed", async () => {
    const { h, sdk, q } = await setup();
    await send(h, q, PROMPT);
    transcript(sdk, { aiTitle: "Login flake" });
    await h.call("session/close", { session_id: SID });
    await sleep(100);
    expect(looks(sdk)).toBe(0);
    expect(titles(h)).toEqual([]);
  });

  it("is not looked for in a resumed session", async () => {
    const sdk = new FakeSdk();
    const id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    sdk.transcripts.set(id, { aiTitle: "An old title", prompts: ["old"] });
    const { h, q } = await setup({ resume: encodeToken(id), title: "Mine" }, sdk);
    expect(q.options.resume).toBe(id);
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
  it("gives Claude the title as `Options.title`, looks for none and sends none", async () => {
    const { h, sdk, q } = await setup({ title: "Refactor the parser" });
    expect(q.options.title).toBe("Refactor the parser");
    expect(q.options.sessionId).toBe(FIRST);
    transcript(sdk, { customTitle: "Refactor the parser" });
    await turn(h, q, TURN1);
    await turn(h, q, TURN2, SECOND);
    await sleep(200);
    expect(looks(sdk)).toBe(0);
    expect(titles(h)).toEqual([]);
  });

  it("treats a blank title as none", async () => {
    const { h, sdk, q } = await setup({ title: "  " });
    expect(q.options.title).toBeUndefined();
    transcript(sdk, { aiTitle: "Login flake" });
    await turn(h, q, TURN1);
    expect((await h.waitFor(SID, "session_title")).title).toBe("Login flake");
  });
});

describe("harnessTitle", () => {
  const info = (facts: TranscriptFacts) => sessionInfo(FIRST, facts);

  it("reads the generated title or a rename, trimmed", () => {
    expect(harnessTitle(info({ aiTitle: "  Login flake ", prompts: [PROMPT] }))).toBe(
      "Login flake",
    );
    expect(harnessTitle(info({ customTitle: "Mine", aiTitle: "Theirs" }))).toBe("Mine");
  });

  it("is not there yet without a title, whatever the summary says", () => {
    expect(harnessTitle(undefined)).toBeUndefined();
    expect(harnessTitle(info({ prompts: [PROMPT] }))).toBeUndefined();
    expect(harnessTitle(info({ prompts: [PROMPT, SECOND] }))).toBeUndefined();
    expect(harnessTitle(info({ summaryHint: "A summary", prompts: [PROMPT] }))).toBeUndefined();
    expect(harnessTitle(info({ customTitle: " \n ", prompts: [PROMPT] }))).toBeUndefined();
  });
});

describe("the fake SDK's session info", () => {
  it("is built the way SDK 0.3.334 builds it", () => {
    expect(info0({ prompts: [PROMPT] })).toEqual({ summary: PROMPT, firstPrompt: PROMPT });
    // Before a title exists the summary is the LAST prompt.
    expect(info0({ prompts: [PROMPT, SECOND] })).toEqual({ summary: SECOND, firstPrompt: PROMPT });
    expect(info0({ summaryHint: "Hint", prompts: [] })).toEqual({ summary: "Hint" });
    // The generated title arrives as `customTitle`; a rename comes first.
    expect(info0({ aiTitle: "Gen", prompts: [PROMPT] })).toEqual({
      summary: "Gen",
      customTitle: "Gen",
      firstPrompt: PROMPT,
    });
    expect(info0({ customTitle: "Mine", aiTitle: "Gen" })).toEqual({
      summary: "Mine",
      customTitle: "Mine",
    });
    expect(sessionInfo(FIRST, {})).toBeUndefined();
  });

  function info0(facts: TranscriptFacts) {
    const i = sessionInfo(FIRST, facts);
    if (i === undefined) return undefined;
    const { sessionId: _id, lastModified: _m, ...rest } = i;
    return rest;
  }
});
