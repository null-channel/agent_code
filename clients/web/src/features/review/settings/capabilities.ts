// Plain-language lines for what an agent can do, from its capabilities. Read from the
// capabilities only, never from the agent's name; values this version does not know are
// shown as they are.

import type { Capabilities } from "@agentcode/protocol";
import { own } from "../../../common/lookup";

const FLAGS: readonly (readonly [keyof Capabilities, string])[] = [
  ["resume", "Reopens after a restart"],
  ["steer", "Takes more input while working"],
  ["fork", "Can be forked from a turn"],
  ["images", "Accepts images"],
  ["plan", "Shows a plan"],
  ["questions", "Asks structured questions"],
  ["subagents", "Runs subagents"],
  ["rate_limits", "Reports rate limits"],
  ["mcp_passthrough", "Uses MCP servers from agentcode"],
];

const LEVELS: Readonly<Record<string, Readonly<Record<string, string>>>> = {
  rewind: {
    none: "Cannot rewind its conversation: a revert restores files only",
    conversation: "Rewinds its conversation on a revert",
    conversation_and_files: "Rewinds its conversation and files on a revert",
  },
  reasoning: {
    none: "Shows no reasoning",
    summary: "Shows a summary of its reasoning",
    full: "Shows its reasoning",
  },
  usage: {
    none: "Reports no token usage",
    context_only: "Reports only how full its context is",
    per_turn: "Reports token usage per turn",
    per_model: "Reports token usage per turn and per model",
  },
  cost: {
    none: "Reports no cost (it may be estimated from tokens)",
    cumulative: "Reports cost as a running total",
    per_turn: "Reports cost per turn",
  },
  system_prompt: {
    none: "Takes no agent-file instructions",
    append: "Adds agent-file instructions to its own",
    replace: "Uses agent-file instructions as its whole system prompt",
  },
};

const LEVEL_NAMES: Readonly<Record<string, string>> = {
  rewind: "Rewind",
  reasoning: "Reasoning",
  usage: "Usage",
  cost: "Cost",
  system_prompt: "Instructions",
};

/** One line per level capability: `[name, sentence]`. */
export function levelLines(caps: Capabilities): [string, string][] {
  return Object.keys(LEVELS).map((k) => {
    const value = String((caps as unknown as Record<string, unknown>)[k] ?? "none");
    return [LEVEL_NAMES[k] ?? k, own(LEVELS[k] ?? {}, value) ?? value];
  });
}

/** The on/off capabilities that are on, as short phrases. */
export function flagLines(caps: Capabilities): string[] {
  return FLAGS.filter(([k]) => caps[k] === true).map(([, label]) => label);
}

const MODES: Readonly<Record<string, string>> = {
  ask: "ask",
  accept_edits: "accept edits",
  plan: "plan",
  auto: "auto",
  full_access: "full access",
};

/** The permission modes it enforces, in words. */
export function modesLine(caps: Capabilities): string {
  const modes = caps.permission_modes ?? [];
  if (modes.length === 0) return "None of its own: it asks before acting";
  return modes.map((m) => own(MODES, m) ?? m).join(", ");
}

const AVAILABILITY: Readonly<Record<string, string>> = {
  available: "Available",
  not_installed: "Not installed",
  unauthenticated: "Not signed in",
  error: "Check failed",
  unknown: "Not checked yet",
};

/** A label for an agent's availability; an unknown value is shown as it is. */
export function availabilityLabel(a: string): string {
  return own(AVAILABILITY, a) ?? a;
}

/** A colour token for an availability: ok, warn or danger; neutral for unknown values. */
export function availabilityTone(a: string): string {
  if (a === "available") return "text-ok";
  if (a === "not_installed" || a === "unauthenticated") return "text-warn";
  if (a === "error") return "text-danger";
  return "text-muted";
}
