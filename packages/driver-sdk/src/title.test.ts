// `SessionEmitter.sessionTitle`: mirrors the Rust `EventEmitter::session_title` (an empty or a
// second title is refused), and the sequence checker's `session_title` rules.

import type { DriverEvent } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { baseCapabilities } from "./capabilities.js";
import { SessionEmitter } from "./emitter.js";
import { DriverError, SequenceError } from "./errors.js";
import { checkEventSequence } from "./validate.js";

function make() {
  const events: DriverEvent[] = [];
  const emitter = new SessionEmitter((e) => events.push(e), baseCapabilities());
  emitter.activate(() => ({ config: {} }));
  return { events, emitter };
}

describe("sessionTitle", () => {
  it("sends a title without usage", () => {
    const { events, emitter } = make();
    expect(emitter.isTitled).toBe(false);
    emitter.sessionTitle("Fix the login bug");
    expect(events[1]).toEqual({ type: "session_title", title: "Fix the login bug" });
    expect(events[1]).not.toHaveProperty("usage");
    expect(emitter.isTitled).toBe(true);
    expect(checkEventSequence(events)).toEqual([]);
  });

  it("sends a title with usage, server-measured fields stripped", () => {
    const { events, emitter } = make();
    emitter.sessionTitle("Title", {
      tokens: { input: 40, output: 6 },
      duration_ms: { total: 1, waiting: 0, working: 1 },
      changes: { added: 1, files: 1, removed: 0 },
    });
    expect(events[1]).toEqual({
      type: "session_title",
      title: "Title",
      usage: { tokens: { input: 40, output: 6 } },
    });
  });

  it("may come after the turn completed, or outside any turn", () => {
    const { events, emitter } = make();
    emitter.startTurn("t1");
    emitter.completeTurn("end_turn");
    emitter.sessionTitle("Late title");
    expect(events.map((e) => e.type)).toEqual([
      "ready",
      "turn_started",
      "turn_completed",
      "session_title",
    ]);
    expect(checkEventSequence(events)).toEqual([]);
  });

  it("refuses an empty title", () => {
    const { events, emitter } = make();
    expect(() => emitter.sessionTitle("")).toThrow(SequenceError);
    expect(() => emitter.sessionTitle("  \n\t")).toThrow(SequenceError);
    expect(emitter.isTitled).toBe(false);
    emitter.sessionTitle("After all");
    expect(events.filter((e) => e.type === "session_title")).toHaveLength(1);
  });

  it("refuses a second title", () => {
    const { events, emitter } = make();
    emitter.sessionTitle("First");
    expect(() => emitter.sessionTitle("Second")).toThrow(SequenceError);
    expect(events.filter((e) => e.type === "session_title")).toEqual([
      { type: "session_title", title: "First" },
    ]);
  });

  it("is held until the session is activated", () => {
    const events: DriverEvent[] = [];
    const emitter = new SessionEmitter((e) => events.push(e));
    emitter.sessionTitle("Early");
    expect(events).toEqual([]);
    emitter.activate(() => ({ config: {} }));
    expect(events.map((e) => e.type)).toEqual(["ready", "session_title"]);
  });

  it("is dropped after close or fatal", () => {
    const closed = make();
    closed.emitter.close();
    closed.emitter.sessionTitle("Too late");
    expect(closed.events.map((e) => e.type)).toEqual(["ready"]);

    const failed = make();
    failed.emitter.fatal(new DriverError("crashed", "gone"));
    failed.emitter.sessionTitle("Too late");
    expect(failed.events.map((e) => e.type)).toEqual(["ready", "fatal"]);
  });
});

describe("checkEventSequence on session_title", () => {
  const ready: DriverEvent = { type: "ready", config: {} };

  it("flags an empty title", () => {
    const problems = checkEventSequence([ready, { type: "session_title", title: " " }]);
    expect(problems).toEqual(["event 1 (session_title): empty title"]);
  });

  it("flags a second title", () => {
    const problems = checkEventSequence([
      ready,
      { type: "session_title", title: "a" },
      { type: "session_title", title: "b" },
    ]);
    expect(problems).toEqual(["event 2 (session_title): session named twice"]);
  });

  it("flags server-measured usage fields", () => {
    const problems = checkEventSequence([
      ready,
      {
        type: "session_title",
        title: "a",
        usage: { duration_ms: { total: 1, waiting: 0, working: 1 } },
      },
    ]);
    expect(problems).toEqual(["event 1 (session_title): usage carries server-measured fields"]);
  });
});
