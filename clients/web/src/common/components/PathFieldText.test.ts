import type { DirectoryEntry } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import {
  completeTab,
  effectivePath,
  fits,
  splitPath,
  takeEntry,
  withoutSlash,
} from "./PathFieldText";

function entry(name: string): DirectoryEntry {
  return { name, path: `/home/me/${name}`, git: false };
}

describe("the directory field's text", () => {
  it("reads an empty field and a lone ~ as the home directory", () => {
    expect(effectivePath("")).toBe("~/");
    expect(effectivePath("   ")).toBe("~/");
    expect(effectivePath("~")).toBe("~/");
    expect(effectivePath("  /srv")).toBe("/srv");
    expect(splitPath("~/code/ag")).toEqual({ dir: "~/code/", name: "ag" });
    expect(splitPath("/")).toEqual({ dir: "/", name: "" });
  });

  it("matches names as the server does", () => {
    expect(fits("Agentcode", "ag")).toBe(true);
    expect(fits("agentcode", "Ag")).toBe(false);
    expect(fits("Agentcode", "Ag")).toBe(true);
    expect(fits(".config", "")).toBe(false);
    expect(fits(".config", ".c")).toBe(true);
  });

  it("takes an entry after the last slash, keeping the beginning as typed", () => {
    expect(takeEntry("~/co", entry("code"))).toBe("~/code/");
    expect(takeEntry("", entry("code"))).toBe("~/code/");
    expect(takeEntry("~", entry("code"))).toBe("~/code/");
    expect(takeEntry("/srv/", entry("www"))).toBe("/srv/www/");
  });

  it("completes to the longest shared beginning, or the only entry", () => {
    expect(completeTab("~/ag", [entry("agentcode"), entry("agents")])).toBe("~/agent");
    expect(completeTab("~/agent", [entry("agentcode"), entry("agents")])).toBeNull();
    expect(completeTab("~/ag", [entry("agentcode")])).toBe("~/agentcode/");
    expect(completeTab("~/code", [entry("code")])).toBe("~/code/");
    expect(completeTab("~/x", [])).toBeNull();
    // In the suggestions' own case, and only as far as they agree.
    expect(completeTab("~/co", [entry("Code-a"), entry("Code-b")])).toBe("~/Code-");
    expect(completeTab("~/co", [entry("Code"), entry("code")])).toBeNull();
  });

  it("compares roots without a trailing slash", () => {
    expect(withoutSlash("/home/me/app/")).toBe("/home/me/app");
    expect(withoutSlash("/")).toBe("/");
  });
});
