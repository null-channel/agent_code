import { describe, expect, it } from "vitest";
import { hrefOf, matchPath, pathFromHash, pathOf } from "./router";

describe("router", () => {
  it("reads the path from the hash", () => {
    expect(pathFromHash("")).toBe("/");
    expect(pathFromHash("#")).toBe("/");
    expect(pathFromHash("#/")).toBe("/");
    expect(pathFromHash("#/s/ses_1/")).toBe("/s/ses_1");
    expect(pathFromHash("#settings")).toBe("/settings");
    expect(hrefOf("/s/x")).toBe("#/s/x");
  });

  it("matches patterns", () => {
    expect(matchPath("/s/:sessionId", "/s/ses_1")).toEqual({ sessionId: "ses_1" });
    expect(matchPath("/s/:sessionId", "/s/ses_1/changes")).toBeNull();
    expect(matchPath("/s/:sessionId/:tab", "/s/ses_1/changes")).toEqual({
      sessionId: "ses_1",
      tab: "changes",
    });
    expect(matchPath("/usage", "/usage")).toEqual({});
    expect(matchPath("/usage", "/usages")).toBeNull();
    expect(matchPath("/files/*", "/files/a/b%20c")).toEqual({ "*": "a/b c" });
    expect(matchPath("/x/:id", "/x/%E0%A4%A")).toEqual({ id: "%E0%A4%A" });
  });

  it("encodes path segments", () => {
    expect(pathOf("s", "a/b")).toBe("/s/a%2Fb");
  });
});
