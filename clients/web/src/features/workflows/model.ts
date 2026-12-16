// Server semantics live in ac-server/src/config/workflows.rs. Keep incomplete
// edits as text until validation so clearing a field never changes its type.
import { EVENTS } from "@agentcode/protocol";
import { parse, stringify } from "smol-toml";

export const events = EVENTS.map((e) => e.name).filter((name) => name !== "sync.lost");
const supported = new Set<string>(["*", ...events]);

export const policies = {
  commit_and_push: "Commit and push",
  manual: "Any manual push",
  all: "Manual or automatic push",
  never: "Never",
};

export type Policy = keyof typeof policies;
export interface Condition {
  pointer: string;
  kind: "string" | "number" | "boolean";
  value: string;
}

export interface Hook {
  on: string[];
  when: Condition[];
  command: string[];
  timeout: string;
}

export interface Draft {
  archive: Policy;
  hooks: Hook[];
}

export const initial: Draft = { archive: "commit_and_push", hooks: [] };

export function newHook(): Hook {
  return { on: [], when: [], command: [""], timeout: "30" };
}

function isPolicy(value: unknown): value is Policy {
  return typeof value === "string" && Object.hasOwn(policies, value);
}

function strings(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((v) => typeof v === "string");
}

function record(value: unknown): value is Record<string, unknown> {
  return (
    typeof value === "object" && value !== null && !Array.isArray(value) && !(value instanceof Date)
  );
}

export function isDraft(value: unknown): value is Draft {
  return (
    record(value) &&
    isPolicy(value.archive) &&
    Array.isArray(value.hooks) &&
    value.hooks.every(
      (h: unknown) =>
        record(h) &&
        strings(h.on) &&
        h.on.every((name) => supported.has(name)) &&
        strings(h.command) &&
        h.command.length > 0 &&
        typeof h.timeout === "string" &&
        Array.isArray(h.when) &&
        h.when.every(
          (c: unknown) =>
            record(c) &&
            typeof c.pointer === "string" &&
            typeof c.value === "string" &&
            (c.kind === "string" || c.kind === "boolean" || c.kind === "number"),
        ),
    )
  );
}

function scalar({ kind, value }: Condition) {
  if (kind === "string") return value;
  if (kind === "boolean") {
    if (value === "true" || value === "false") return value === "true";
    throw new Error("Choose true or false.");
  }
  if (/^-?\d+$/.test(value)) {
    const integer = BigInt(value);
    if (BigInt.asIntN(64, integer) !== integer) throw new Error("Use a signed 64-bit integer.");
    return integer;
  }
  if (!/^-?\d+(\.\d+)?([eE][+-]?\d+)?$/.test(value) || !Number.isFinite(Number(value))) {
    throw new Error("Enter a finite number.");
  }
  return Number(value);
}

export function conditionError(when: Condition[]): string | null {
  const seen = new Set<string>();
  for (const [i, c] of when.entries()) {
    const prefix = `Condition ${i + 1} — `;
    if (!c.pointer.startsWith("/") || /~(?![01])/.test(c.pointer)) {
      return `${prefix}Use a JSON pointer starting with / and escape ~ as ~0 and / as ~1 in field names.`;
    }
    if (seen.has(c.pointer)) return `${prefix}Each field can appear only once.`;
    seen.add(c.pointer);
    try {
      scalar(c);
    } catch (error) {
      return prefix + (error instanceof Error ? error.message : "Invalid value.");
    }
  }
  return null;
}

export function errors(hook: Hook) {
  const { on, when, command, timeout } = hook;
  return {
    trigger:
      on.length === 0
        ? "Select at least one event."
        : on.some((name) => !supported.has(name))
          ? "Unsupported workflow event."
          : null,
    condition: conditionError(when),
    action: !command[0]?.startsWith("/")
      ? "Enter an absolute executable path."
      : command.some((arg) => arg.includes("\0"))
        ? "Commands cannot contain NUL characters."
        : !/^\d+$/.test(timeout) || Number(timeout) < 1 || Number(timeout) > 3600
          ? "Timeout must be 1 to 3600 whole seconds."
          : null,
  };
}

function validate(hook: Hook) {
  const issue = Object.values(errors(hook)).find(Boolean);
  if (issue) throw new Error(issue);
}

function table(value: unknown, fields?: string[]) {
  if (!record(value)) throw new Error("Expected a TOML table.");
  if (fields) {
    for (const key of Object.keys(value)) {
      if (!fields.includes(key)) throw new Error(`Unknown workflow field “${key}”.`);
    }
  }
  return value;
}

function readHook(value: unknown): Hook {
  const {
    on,
    command,
    timeout_secs = 30n,
    when = {},
  } = table(value, ["on", "command", "when", "timeout_secs"]);
  if (!strings(on)) throw new Error("Use an array of event names for on.");
  if (!strings(command)) throw new Error("Use an array of strings for command.");
  if (typeof timeout_secs !== "bigint") throw new Error("Use whole seconds for timeout_secs.");
  const conditions = Object.entries(table(when)).map(([pointer, v]): Condition => {
    if (typeof v === "string") return { pointer, kind: "string", value: v };
    if (typeof v === "boolean") return { pointer, kind: "boolean", value: String(v) };
    if (typeof v === "bigint") return { pointer, kind: "number", value: String(v) };
    if (typeof v === "number" && Number.isFinite(v)) {
      // serde_json distinguishes 1 from 1.0 when comparing event fields.
      return { pointer, kind: "number", value: Number.isInteger(v) ? v.toFixed(1) : String(v) };
    }
    throw new Error("Conditions must compare against strings, booleans or finite numbers.");
  });
  const hook = { on, when: conditions, command, timeout: String(timeout_secs) };
  validate(hook);
  return { ...hook, on: on.includes("*") ? ["*"] : [...new Set(on)] };
}

export function importToml(text: string): Draft {
  const { workflows } = parse(text, { integersAsBigInt: true, maxDepth: 64 });
  if (workflows === undefined) throw new Error("Include [workflows] or [[workflows.hooks]].");
  const { archive_after_push = initial.archive, hooks = [] } = table(workflows, [
    "archive_after_push",
    "hooks",
  ]);
  if (!isPolicy(archive_after_push)) throw new Error("Unknown archive_after_push policy.");
  if (!Array.isArray(hooks)) throw new Error("Use [[workflows.hooks]] for each hook.");
  return {
    archive: archive_after_push,
    hooks: hooks.map((value, i) => {
      try {
        return readHook(value);
      } catch (error) {
        throw new Error(
          `Hook ${i + 1} — ${error instanceof Error ? error.message : "Invalid hook."}`,
        );
      }
    }),
  };
}

export function exportToml(draft: Draft): string {
  const hooks = draft.hooks.map((hook) => {
    validate(hook);
    const when = Object.fromEntries(hook.when.map((c) => [c.pointer, scalar(c)]));
    return {
      on: hook.on,
      command: hook.command,
      timeout_secs: BigInt(hook.timeout),
      when: hook.when.length ? when : undefined,
    };
  });
  return stringify(
    {
      workflows: { archive_after_push: draft.archive, hooks: hooks.length ? hooks : undefined },
    },
    { numbersAsFloat: true },
  );
}
