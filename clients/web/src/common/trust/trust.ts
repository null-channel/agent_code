// Trusting a project: what a project's trust looks like to the person, and small helpers.
//
// A project's own files (`.agentcode/config.toml`, `.agentcode/agents/*.md`) define agents,
// the commands the server runs for them and MCP servers. The server ignores them until a
// person trusts the project (`project/trust`, admin scope), after reviewing what trusting
// would load (`project/config`). Nothing here decides anything from a message's text.

import { type AgentClient, isClientError, isRpcError } from "@agentcode/client";
import type {
  AgentOrigin,
  PermissionMode,
  Project,
  ProjectConfigAgent,
  ProjectConfigResult,
  ProjectConfigRule,
} from "@agentcode/protocol";

/** Whether the project has its own configuration that is not loaded: something to trust. */
export function needsTrust(project: Project | null | undefined): boolean {
  return project != null && project.local_config === true && project.trusted !== true;
}

/** Whether the project is trusted. */
export function isTrusted(project: Project | null | undefined): boolean {
  return project?.trusted === true;
}

/** JSON with every object's keys sorted, so two equal values give the same text. */
export function canonicalJson(value: unknown): string {
  return JSON.stringify(value, (_key, v: unknown) => {
    if (v === null || typeof v !== "object" || Array.isArray(v)) return v;
    const sorted: Record<string, unknown> = {};
    for (const k of Object.keys(v as Record<string, unknown>).sort()) {
      sorted[k] = (v as Record<string, unknown>)[k];
    }
    return sorted;
  });
}

/**
 * Whether two previews describe the same configuration: the same files, agents, MCP
 * servers, problems and permission rules. The `trusted` flag is not part of what was
 * reviewed. Used only against a server that gives no digest.
 */
export function samePreview(a: ProjectConfigResult, b: ProjectConfigResult): boolean {
  const { trusted: _a, ...ra } = a;
  const { trusted: _b, ...rb } = b;
  const norm = (r: Omit<ProjectConfigResult, "trusted">) => ({
    files: r.files ?? [],
    agents: r.agents ?? [],
    mcp_servers: r.mcp_servers ?? [],
    problems: r.problems ?? [],
    permission_rules: r.permission_rules ?? [],
  });
  return canonicalJson(norm(ra)) === canonicalJson(norm(rb));
}

let counter = 0;

/** A fresh idempotency key for one `project/trust` attempt. */
export function newIdempotencyKey(): string {
  const c = globalThis.crypto;
  if (c !== undefined && typeof c.randomUUID === "function") return `trust-${c.randomUUID()}`;
  counter += 1;
  return `trust-${Date.now().toString(36)}-${counter}-${Math.random().toString(36).slice(2)}`;
}

/**
 * Whether a refused call is the server saying the project is not trusted: an
 * `invalid_state` error while the project has configuration of its own that is not loaded.
 * Decided from the error's code and the project's state, never from the message.
 */
export function isTrustRefusal(error: unknown, project: Project | null | undefined): boolean {
  return isRpcError(error, "invalid_state") && needsTrust(project);
}

/**
 * Whether a refused call that ran on `agentId` was refused because the project is not
 * trusted: `isTrustRefusal`, and the project's own files define an agent with that id (asked
 * with `project/config`). Other `invalid_state` refusals in such a project ("no turn is
 * running", an agent that is no longer configured) are not about trust and are shown as they
 * are. When the project's files cannot be read, the refusal is shown as it is.
 */
export async function isTrustRefusalFor(
  call: AgentClient["call"],
  error: unknown,
  project: Project | null | undefined,
  agentId: string,
): Promise<boolean> {
  if (project == null || !isTrustRefusal(error, project)) return false;
  try {
    const config = await call("project/config", { project_id: project.id });
    return (config.agents ?? []).some((a) => a.id === agentId);
  } catch {
    return false;
  }
}

/**
 * Whether `project/trust` given a digest was refused because the project's files no longer
 * match it: the `conflict` error. Decided from the code, never from the message.
 */
export function isStalePreview(error: unknown): boolean {
  return isRpcError(error, "conflict");
}

/** A rule with its place in its list (from 1): within a list the last rule that matches decides. */
export interface NumberedRule {
  readonly n: number;
  readonly rule: ProjectConfigRule;
}

/** Rules grouped by what they decide, each group in list order. */
export interface RuleGroups {
  /** Rules that let an agent act without asking. */
  readonly allow: NumberedRule[];
  /** Rules that ask first or refuse. */
  readonly askDeny: NumberedRule[];
  /** Rules with an effect this client does not know: it cannot say they are harmless. */
  readonly unknown: NumberedRule[];
}

const ASK_OR_DENY: ReadonlySet<string> = new Set(["ask", "deny"]);

/** A list of rules grouped: allow, then ask and deny, then effects this client does not know. */
export function groupRules(rules: readonly ProjectConfigRule[] | undefined): RuleGroups {
  const numbered = (rules ?? []).map((rule, i) => ({ n: i + 1, rule }));
  return {
    allow: numbered.filter((r) => r.rule.effect === "allow"),
    askDeny: numbered.filter((r) => ASK_OR_DENY.has(r.rule.effect)),
    unknown: numbered.filter((r) => r.rule.effect !== "allow" && !ASK_OR_DENY.has(r.rule.effect)),
  };
}

/** A project's own permission rules (its configuration file's), grouped. */
export function rulesByEffect(preview: ProjectConfigResult): RuleGroups {
  return groupRules(preview.permission_rules);
}

/**
 * Whether an agent carries rules the preview does not list in full: the server left out
 * rules it could not read (`rules_incomplete`), or an older server says only that the agent
 * has some (`permission_rules`) and gives no `rules`.
 */
export function hasUnlistedRules(agent: ProjectConfigAgent): boolean {
  return (
    agent.rules_incomplete === true ||
    (agent.permission_rules === true && (agent.rules ?? []).length === 0)
  );
}

/**
 * What a default permission mode means for asking: `none` for full access and auto, which
 * act without asking the person; `unknown` for a mode this client does not know; `asks`
 * otherwise, and when the agent sets none.
 */
export function modeAsking(mode: PermissionMode | undefined): "asks" | "none" | "unknown" {
  if (mode === undefined) return "asks";
  if (mode === "full_access" || mode === "auto") return "none";
  if (mode === "ask" || mode === "accept_edits" || mode === "plan") return "asks";
  return "unknown";
}

/** What a preview defines, counted, for the line at the top of the trust dialog. */
export interface PreviewCounts {
  readonly agents: number;
  /** Command lines the server would run: agents' and MCP servers'. */
  readonly commands: number;
  readonly mcpServers: number;
  /** Allow rules, the project's own and its agents' together: each acts without asking. */
  readonly allowRules: number;
  /** Allow rules in the project's own table. */
  readonly projectAllowRules: number;
  /** Allow rules in the agents' own rules. */
  readonly agentAllowRules: number;
  /** Rules (the project's and its agents') with an effect this client does not know. */
  readonly unknownEffectRules: number;
  /** Agents whose default permission mode is full access or auto: they do not ask. */
  readonly agentsNotAsking: number;
  /** Agents whose default permission mode this client does not know. */
  readonly agentsUnknownMode: number;
  /**
   * Agents that carry permission rules the preview does not list in full (the server could
   * not read some, or an older server gives only the `permission_rules` flag), so they may
   * allow actions too.
   */
  readonly agentsWithUnlistedRules: number;
  readonly problems: number;
}

export function previewCounts(preview: ProjectConfigResult): PreviewCounts {
  const agents = preview.agents ?? [];
  const mcp = preview.mcp_servers ?? [];
  const problems =
    (preview.files ?? []).filter((f) => f.problem !== undefined).length +
    (preview.problems ?? []).length;
  const own = rulesByEffect(preview);
  const ofAgents = agents.map((a) => groupRules(a.rules));
  const sum = (f: (g: RuleGroups) => number) => ofAgents.reduce((n, g) => n + f(g), 0);
  const projectAllowRules = own.allow.length;
  const agentAllowRules = sum((g) => g.allow.length);
  return {
    agents: agents.length,
    commands:
      agents.filter((a) => a.command !== undefined).length +
      mcp.filter((m) => m.command !== undefined).length,
    mcpServers: mcp.length,
    allowRules: projectAllowRules + agentAllowRules,
    projectAllowRules,
    agentAllowRules,
    unknownEffectRules: own.unknown.length + sum((g) => g.unknown.length),
    agentsNotAsking: agents.filter((a) => modeAsking(a.permission_mode) === "none").length,
    agentsUnknownMode: agents.filter((a) => modeAsking(a.permission_mode) === "unknown").length,
    agentsWithUnlistedRules: agents.filter(hasUnlistedRules).length,
    problems,
  };
}

/** "1 agent", "2 agents". */
export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** Whether a call was refused for lack of a scope. */
export function isForbidden(error: unknown): boolean {
  return isRpcError(error, "forbidden");
}

/** One line for a failed call. */
export function errorMessage(error: unknown): string {
  if (isRpcError(error)) {
    return error.message.trim() === "" ? `Error ${error.code}` : error.message;
  }
  if (isClientError(error)) return error.message || error.kind;
  if (error instanceof Error) return error.message;
  return String(error);
}

/** A path quoted for a POSIX shell, unquoted when it needs no quoting. */
export function shellQuote(text: string): string {
  if (/^[A-Za-z0-9_./:=@%+-]+$/.test(text)) return text;
  return `'${text.replace(/'/g, `'\\''`)}'`;
}

/** The command that trusts (or untrusts) the project on the server's machine. */
export function cliCommand(action: "trust" | "untrust" | "config", root: string): string {
  return `agentcode projects ${action} ${shellQuote(root)}`;
}

/**
 * The word a table gives for `key`, only when the table itself has it: a key from a project's
 * files (`__proto__`, `constructor`, `toString`) must not find what every object inherits.
 */
export function wordFor(table: Readonly<Record<string, string>>, key: string): string | undefined {
  return Object.hasOwn(table, key) ? table[key] : undefined;
}

const ORIGIN_LABELS: Readonly<Record<string, string>> = {
  built_in: "Built in",
  user: "Your configuration",
  project: "This project",
};

/** A short label for where an agent comes from. Absent means the server did not say. */
export function originLabel(origin: AgentOrigin | undefined): string {
  if (origin === undefined) return "Origin unknown";
  return wordFor(ORIGIN_LABELS, origin) ?? origin;
}

const REPLACES_LABELS: Readonly<Record<string, string>> = {
  built_in: "the built-in agent",
  user: "the agent from your configuration",
  project: "another agent of this project",
};

/** What a project agent replaces, as words: "the built-in agent". */
export function replacesLabel(origin: AgentOrigin): string {
  return wordFor(REPLACES_LABELS, origin) ?? `the agent from ${origin}`;
}
