import { describe, expect, it } from "vitest";
import { errors, exportToml, importToml, initial, isDraft, newHook, policies } from "./model";

const example = `
[credentials]
token = "unrelated-secret"
[workflows]
archive_after_push = "manual"

[[workflows.hooks]]
on = ["turn.completed", "workspace.pushed"]
when = { "/data/turn/status" = "completed", "/data/pushed" = true, "/seq" = 9223372036854775807, "/cost" = 1.0 }
command = ["/home/me/bin/notify", "--quiet", "two words", "", 'a"b']

[[workflows.hooks]]
on = ["*"]
command = ["/bin/program"]
timeout_secs = 3600
`;

describe("server workflow configuration", () => {
  it("round trips workflow fields, exact argv and numeric types without unrelated config", () => {
    const draft = importToml(example);
    expect(draft.archive).toBe("manual");
    expect(draft.hooks[0]).toEqual({
      on: ["turn.completed", "workspace.pushed"],
      when: [
        { pointer: "/data/turn/status", kind: "string", value: "completed" },
        { pointer: "/data/pushed", kind: "boolean", value: "true" },
        { pointer: "/seq", kind: "number", value: "9223372036854775807" },
        { pointer: "/cost", kind: "number", value: "1.0" },
      ],
      command: ["/home/me/bin/notify", "--quiet", "two words", "", 'a"b'],
      timeout: "30",
    });
    const toml = exportToml(draft);
    expect(toml).not.toContain("unrelated-secret");
    expect(toml).toContain('"/cost" = 1.0');
    expect(importToml(toml)).toEqual(draft);
  });

  it("handles the default policy, hooks alone, and all archive choices", () => {
    expect(importToml("[workflows]")).toEqual(initial);
    expect(importToml('[[workflows.hooks]]\non=["*"]\ncommand=["/a"]').archive).toBe(
      initial.archive,
    );
    for (const policy of Object.keys(policies)) {
      const draft = importToml(`[workflows]\narchive_after_push="${policy}"`);
      expect(importToml(exportToml(draft)).archive).toBe(policy);
    }
  });

  it("escapes command arguments and pointers that look like TOML", () => {
    const hook = newHook();
    hook.on = ["*"];
    hook.command = ["/a", '"]\n[[workflows.hooks]]\non=["*"]', "\t\\", "😀"];
    hook.when = [{ pointer: '/a~1b."c', kind: "string", value: 'a\nb"' }];
    const draft = { ...initial, hooks: [hook] };
    expect(importToml(exportToml(draft))).toEqual(draft);
  });

  it.each([
    ["[other]", "Include"],
    ["[workflows]\nfoo=true", "Unknown"],
    ["[workflows]\narchive_after_push='constructor'", "Unknown"],
    ["[workflows]\nhooks=1", "hooks"],
    ['[[workflows.hooks]]\non=[]\ncommand=["/a"]', "at least one"],
    ['[[workflows.hooks]]\non=["*", "sync.lost"]\ncommand=["/a"]', "Unsupported"],
    ['[[workflows.hooks]]\non=["bad"]\ncommand=["/a"]', "Unsupported"],
    ['[[workflows.hooks]]\non=["*"]\ncommand=["relative"]', "absolute"],
    ['[[workflows.hooks]]\non=["*"]\ncommand=["/a"]\ntimeout_secs=1.0', "whole seconds"],
    ['[[workflows.hooks]]\non=["*"]\ncommand=["/a"]\nwhen={"/data"=[]}', "Conditions"],
    ['[[workflows.hooks]]\non=["*"]\ncommand=["/a"]\nwhen={"/data"=inf}', "Conditions"],
  ])("rejects invalid imports (%s)", (text, reason) => {
    expect(() => importToml(text)).toThrow(reason);
  });

  it("refuses ambiguous and incomplete edits", () => {
    const hook = { ...newHook(), on: ["*"], command: ["/a"] };
    for (const timeout of ["0", "3601", "1.5", "1e3", ""]) {
      expect(errors({ ...hook, timeout }).action).toContain("Timeout");
    }
    expect(errors({ ...hook, command: ["/a", "\0"] }).action).toContain("NUL");
    hook.when = [{ pointer: "/x", kind: "number", value: "0.25" }];
    expect(errors(hook).condition).toBeNull();
    hook.when.push({ pointer: "/x", kind: "string", value: "ok" });
    expect(() => exportToml({ ...initial, hooks: [hook] })).toThrow("only once");
    hook.when = [{ pointer: "x", kind: "number", value: "1" }];
    expect(errors(hook).condition).toContain("JSON pointer");
    hook.when = [{ pointer: "/x", kind: "number", value: "1e9999" }];
    expect(errors(hook).condition).toContain("finite");
  });

  it("recovers incomplete drafts but rejects corrupt shapes", () => {
    expect(isDraft({ ...initial, hooks: [newHook()] })).toBe(true);
    expect(isDraft({ ...initial, hooks: [null] })).toBe(false);
    expect(isDraft({ ...initial, hooks: [{ ...newHook(), when: [{ pointer: 1 }] }] })).toBe(false);
  });
});
