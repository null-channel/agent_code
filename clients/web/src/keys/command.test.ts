// The command line's logic, alone: finding commands, completing names and arguments.

import { describe, expect, it } from "vitest";
import { defineKeys } from "./catalog";
import { type CommandLineState, complete, completionsFor, findCommands } from "./command";
import type { LiveCommand, Registration } from "./registry";
import { splitCommand } from "./registry";

const MAP = defineKeys({
  section: "Test commands",
  commands: { settings: "s", sessions: "s", theme: "t", "<number>": "n" },
});

const reg = { map: MAP } as unknown as Registration;

function cmd(name: string, complete?: (argv: readonly string[]) => readonly string[]): LiveCommand {
  return {
    name,
    doc: { help: name },
    run: () => {},
    reg,
    ...(complete !== undefined ? { complete } : {}),
  };
}

const commands = [
  cmd("settings", (argv) => (argv.length === 1 ? ["servers", "appearance", "keyboard"] : [])),
  cmd("sessions"),
  cmd("theme", () => ["light", "dark", "system"]),
  cmd("<number>"),
];

const line = (text: string): CommandLineState => ({ text, context: null, completion: null });

describe("splitCommand", () => {
  it("splits a name from its arguments, and reads a number as <number>", () => {
    expect(splitCommand("  usage 7d by model ")).toEqual({ name: "usage", args: "7d by model" });
    expect(splitCommand("12")).toEqual({ name: "<number>", args: "12" });
    expect(splitCommand("")).toEqual({ name: "", args: "" });
  });
});

describe("findCommands", () => {
  it("takes an exact name, else a unique beginning", () => {
    expect(findCommands("theme", commands).map((c) => c.name)).toEqual(["theme"]);
    expect(findCommands("th", commands).map((c) => c.name)).toEqual(["theme"]);
    expect(findCommands("se", commands)).toEqual([]);
    expect(findCommands("set", commands).map((c) => c.name)).toEqual(["settings"]);
    expect(findCommands("nope", commands)).toEqual([]);
  });
});

describe("completion", () => {
  it("completes names, leaving out <number>", () => {
    expect(completionsFor("", commands).items).toEqual(["sessions", "settings", "theme"]);
    expect(completionsFor("se", commands)).toEqual({ start: 0, items: ["sessions", "settings"] });
  });

  it("completes arguments by the word being typed", () => {
    expect(completionsFor("theme d", commands)).toEqual({ start: 6, items: ["dark"] });
    expect(completionsFor("theme ", commands).items).toEqual(["light", "dark", "system"]);
    expect(completionsFor("settings keyboard ", commands).items).toEqual([]);
    expect(completionsFor("sessions x", commands).items).toEqual([]);
  });

  it("fills in one choice with a space after it", () => {
    expect(complete(line("th"), commands, false).text).toBe("theme ");
    expect(complete(line("theme da"), commands, false).text).toBe("theme dark ");
  });

  it("fills in what several share, then goes round them, and back with Shift+Tab", () => {
    let s = complete(line("s"), commands, false);
    expect(s.text).toBe("se");
    expect(s.completion?.items).toEqual(["sessions", "settings"]);
    s = complete(s, commands, false);
    expect(s.text).toBe("sessions");
    s = complete(s, commands, false);
    expect(s.text).toBe("settings");
    s = complete(s, commands, false);
    expect(s.text).toBe("sessions");
    s = complete(s, commands, true);
    expect(s.text).toBe("settings");
  });

  it("leaves the line alone when nothing fits", () => {
    const s = line("xyz");
    expect(complete(s, commands, false)).toBe(s);
  });
});
