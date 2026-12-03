// Trusting a project: what a project's trust looks like to the person, and small helpers.
//
// A project's own files (`.agentcode/config.toml`, `.agentcode/agents/*.md`) define agents,
// the commands the server runs for them and MCP servers. The server ignores them until a
// person trusts the project (`project/trust`, admin scope), after reviewing what trusting
// would load (`project/config`). Nothing here decides anything from a message's text.

import { type AgentClient, isClientError, isRpcError } from "@agentcode/client";
import type {
  AgentOrigin,
  Project,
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

/** A project's permission rules, allow rules first, each group in file order. */
export function rulesByEffect(preview: ProjectConfigResult): {
  allow: ProjectConfigRule[];
  other: ProjectConfigRule[];
} {
  const rules = preview.permission_rules ?? [];
  return {
    allow: rules.filter((r) => r.effect === "allow"),
    other: rules.filter((r) => r.effect !== "allow"),
  };
}

/** What a preview defines, counted, for the line at the top of the trust dialog. */
export interface PreviewCounts {
  readonly agents: number;
  /** Command lines the server would run: agents' and MCP servers'. */
  readonly commands: number;
  readonly mcpServers: number;
  readonly allowRules: number;
  /**
   * Agents whose own definition carries permission rules (`permissions` in an agent file).
   * `project/config` says only that they do, not which rules, so they may allow actions too.
   */
  readonly agentsWithRules: number;
  readonly problems: number;
}

export function previewCounts(preview: ProjectConfigResult): PreviewCounts {
  const agents = preview.agents ?? [];
  const mcp = preview.mcp_servers ?? [];
  const problems =
    (preview.files ?? []).filter((f) => f.problem !== undefined).length +
    (preview.problems ?? []).length;
  return {
    agents: agents.length,
    commands:
      agents.filter((a) => a.command !== undefined).length +
      mcp.filter((m) => m.command !== undefined).length,
    mcpServers: mcp.length,
    allowRules: rulesByEffect(preview).allow.length,
    agentsWithRules: agents.filter((a) => a.permission_rules === true).length,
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

const ORIGIN_LABELS: Readonly<Record<string, string>> = {
  built_in: "Built in",
  user: "Your configuration",
  project: "This project",
};

/** A short label for where an agent comes from. Absent means the server did not say. */
export function originLabel(origin: AgentOrigin | undefined): string {
  if (origin === undefined) return "Origin unknown";
  return ORIGIN_LABELS[origin] ?? origin;
}

const REPLACES_LABELS: Readonly<Record<string, string>> = {
  built_in: "the built-in agent",
  user: "the agent from your configuration",
  project: "another agent of this project",
};

/** What a project agent replaces, as words: "the built-in agent". */
export function replacesLabel(origin: AgentOrigin): string {
  return REPLACES_LABELS[origin] ?? `the agent from ${origin}`;
}
