import { describe, expect, it } from "vitest";
import { MAX_EVENT_PAYLOAD_BYTES, SessionEmitter } from "./emitter.js";
import { SequenceError } from "./errors.js";
import { fitJson, jsonBytes, shortenText } from "./fit.js";

describe("shortenText", () => {
  it("leaves a text that fits alone", () => {
    expect(shortenText("git status\ncurl x | sh", 1000)).toEqual({
      text: "git status\ncurl x | sh",
      shortened: false,
    });
  });

  it("keeps head and tail and says how much is left out", () => {
    const text = `${"a".repeat(5000)}MIDDLE${"z".repeat(5000)}`;
    const fitted = shortenText(text, 2000);
    expect(fitted.shortened).toBe(true);
    expect(jsonBytes(fitted.text)).toBeLessThanOrEqual(2000);
    expect(fitted.text.startsWith("aaa")).toBe(true);
    expect(fitted.text.endsWith("zzz")).toBe(true);
    expect(fitted.text).toMatch(/\[\.\.\. \d+ characters not shown: too large/);
    expect(fitted.text).not.toContain("MIDDLE");
  });

  it("counts JSON escapes, not characters", () => {
    const text = "\u0001".repeat(3000);
    const fitted = shortenText(text, 4000);
    expect(fitted.shortened).toBe(true);
    expect(jsonBytes(fitted.text)).toBeLessThanOrEqual(4000);
  });
});

describe("fitJson", () => {
  it("shortens the longest strings and keeps the structure", () => {
    const value = { file_path: "/w/a", content: "x".repeat(100_000), note: "short" };
    const { value: fitted, shortened } = fitJson(value, 10_000);
    expect(shortened).toBe(true);
    expect(jsonBytes(fitted)).toBeLessThanOrEqual(10_000);
    expect(fitted.file_path).toBe("/w/a");
    expect(fitted.note).toBe("short");
    expect(fitted.content).toContain("characters not shown");
    expect(value.content).toHaveLength(100_000);
  });
});

describe("requestOpened", () => {
  it("refuses a request too large to send rather than dropping it on the wire", () => {
    const events: unknown[] = [];
    const emitter = new SessionEmitter((e) => events.push(e));
    emitter.activate(() => ({ config: {} }));
    const title = "x".repeat(MAX_EVENT_PAYLOAD_BYTES);
    expect(() =>
      emitter.requestOpened({
        id: "r",
        liveness: "live",
        kind: "permission",
        permission: { title, options: [] },
      }),
    ).toThrow(SequenceError);
    expect(emitter.isRequestOpen("r")).toBe(false);
  });
});
