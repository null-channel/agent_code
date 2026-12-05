// What `:model`, `:effort`, `:mode` and `:config <key> [value]` work on (docs/keyboard.md
// 3.10): exactly what the session's capabilities offer (its `config` options, and its
// `permission_modes`), the current value, the values to complete, and a typed value read
// as the option's kind wants it. The composer's pickers offer the same values.

import type {
  Capabilities,
  ConfigEffect,
  ConfigOption,
  ConfigValue,
  SessionConfig,
} from "@agentcode/protocol";

/** One option a command can set. */
export interface ConfigTarget {
  readonly key: string;
  readonly label: string;
  readonly kind: string;
  /** The allowed values (for a choice), or null for free values. */
  readonly choices: readonly { readonly value: ConfigValue; readonly label: string }[] | null;
  readonly current: ConfigValue | undefined;
}

/** The key the permission mode is set with. */
export const MODE_KEY = "permission_mode";

function currentOf(option: ConfigOption, config: SessionConfig): ConfigValue | undefined {
  if (option.key === "model") return config.model ?? option.default;
  if (option.key === "effort") return config.effort ?? option.default;
  return config.options?.[option.key] ?? option.default;
}

/** Every option of the session, and the permission mode when it has modes. */
export function configTargets(caps: Capabilities, config: SessionConfig): ConfigTarget[] {
  const out: ConfigTarget[] = caps.config.map((o) => ({
    key: o.key,
    label: o.label,
    kind: o.kind,
    choices:
      o.kind === "select"
        ? (o.choices ?? []).map((c) => ({ value: c.value, label: c.label }))
        : null,
    current: currentOf(o, config),
  }));
  if (caps.permission_modes.length > 0) {
    out.push({
      key: MODE_KEY,
      label: "Mode",
      kind: "select",
      choices: caps.permission_modes.map((m) => ({ value: m, label: m })),
      current: config.permission_mode ?? "ask",
    });
  }
  return out;
}

/** What Tab offers for a value. */
export function valueChoices(target: ConfigTarget): string[] {
  if (target.choices !== null) return target.choices.map((c) => String(c.value));
  if (target.kind === "boolean") return ["true", "false"];
  return [];
}

/** The typed text as the option's value, or null when it is not one it takes. */
export function parseValue(target: ConfigTarget, text: string): ConfigValue | null {
  if (target.choices !== null) {
    const found =
      target.choices.find((c) => String(c.value) === text) ??
      target.choices.find((c) => c.label.toLowerCase() === text.toLowerCase());
    return found === undefined ? null : found.value;
  }
  switch (target.kind) {
    case "boolean":
      if (["true", "on", "yes"].includes(text.toLowerCase())) return true;
      if (["false", "off", "no"].includes(text.toLowerCase())) return false;
      return null;
    case "number": {
      const n = Number(text);
      return text.trim() !== "" && Number.isFinite(n) ? n : null;
    }
    default:
      return text;
  }
}

/** The current value in words. */
export function describeValue(target: ConfigTarget): string {
  if (target.current === undefined) return `${target.label}: the agent's default`;
  const choice = target.choices?.find((c) => c.value === target.current);
  return `${target.label}: ${choice?.label ?? String(target.current)}`;
}

/** When a change takes effect, in words (an unknown effect counts as needing a restart). */
export function effectText(effect: ConfigEffect): string {
  switch (effect) {
    case "immediate":
      return "applied now";
    case "next_turn":
      return "applies from the next turn";
    default:
      return "applies after the agent restarts, between turns";
  }
}

/** Whether setting this value asks first (full access, as the mode picker does). */
export function asksFirst(key: string, value: ConfigValue): boolean {
  return key === MODE_KEY && value === "full_access";
}
