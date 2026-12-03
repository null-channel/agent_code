// The Claude agent's settings (`agent_settings` in `session/open` and `driver/probe`).
//
// Accepted keys:
//   path               the `claude` program to run; default: `claude` on PATH
//   file_checkpointing boolean, default true: lets `rewind` restore files too
//   setting_sources    list of "user", "project", "local": which settings files Claude loads;
//                      default: all of them, as Claude does on its own, in a trusted project;
//                      only "user" in a project nobody trusted (see `allowedSources`)
//
// Rule 3 of architecture.md section 11 (O1): no setting may carry a credential. A key that
// looks like one (or a value that looks like an Anthropic key) is refused, and so is `env`:
// the bridge passes its environment through untouched and offers no way to add to it. Other
// keys are ignored.

import { invalidParams } from "@agentcode/driver-sdk";
import type { SettingSource } from "@anthropic-ai/claude-agent-sdk";

/** Parsed settings. */
export interface ClaudeSettings {
  /** The `claude` program, when set. */
  path?: string;
  /** Track file changes so `rewind` restores files. */
  fileCheckpointing: boolean;
  /** Which settings files Claude loads; absent for all. */
  settingSources?: SettingSource[];
}

const CREDENTIAL_KEY = /(api[_-]?key|token|secret|passw|credential|oauth|auth|cookie|bearer)/i;
const CREDENTIAL_VALUE = /\bsk-ant-/;
const SOURCES: readonly string[] = ["user", "project", "local"];

/** Parses `agent_settings`. Throws `invalid_params` for a credential or a malformed value. */
export function parseSettings(raw: { [key: string]: unknown } | undefined): ClaudeSettings {
  const settings: ClaudeSettings = { fileCheckpointing: true };
  if (raw === undefined) return settings;
  refuseCredentials(raw, "");
  if ("env" in raw) {
    throw invalidParams(
      "the Claude agent takes no `env` setting: it runs with agentcode's environment unchanged",
    );
  }
  if (raw.path !== undefined) {
    if (typeof raw.path !== "string" || raw.path === "") {
      throw invalidParams("`path` must be the path of the `claude` program");
    }
    settings.path = raw.path;
  }
  if (raw.file_checkpointing !== undefined) {
    if (typeof raw.file_checkpointing !== "boolean") {
      throw invalidParams("`file_checkpointing` must be true or false");
    }
    settings.fileCheckpointing = raw.file_checkpointing;
  }
  if (raw.setting_sources !== undefined) {
    const value = raw.setting_sources;
    if (!Array.isArray(value) || value.some((s) => typeof s !== "string" || !SOURCES.includes(s))) {
      throw invalidParams('`setting_sources` must list "user", "project" or "local"');
    }
    settings.settingSources = value as SettingSource[];
  }
  return settings;
}

/** Every source Claude Code knows: what it loads when none are named. */
export const ALL_SOURCES: readonly SettingSource[] = ["user", "project", "local"];

/**
 * The settings sources Claude may load. A project a person has not trusted (`project_trusted`
 * absent or false in `session/open`) gets the user's own settings only: nothing from its
 * `.claude/` directory, `CLAUDE.md` files or `.claude/settings.local.json`, so none of its hooks,
 * permissions, plugins, skills, commands, subagents or instructions take effect. The agent's
 * `setting_sources` may narrow that further but never widen it.
 */
export function allowedSources(
  chosen: readonly SettingSource[] | undefined,
  trusted: boolean,
): SettingSource[] {
  const base = chosen ?? ALL_SOURCES;
  return trusted ? [...base] : base.filter((s) => s === "user");
}

function refuseCredentials(value: unknown, at: string): void {
  if (typeof value === "string") {
    if (CREDENTIAL_VALUE.test(value)) throw credentialError(at);
    return;
  }
  if (Array.isArray(value)) {
    for (const [i, v] of value.entries()) refuseCredentials(v, `${at}[${i}]`);
    return;
  }
  if (typeof value !== "object" || value === null) return;
  for (const [key, v] of Object.entries(value)) {
    const path = at === "" ? key : `${at}.${key}`;
    if (CREDENTIAL_KEY.test(key)) throw credentialError(path);
    refuseCredentials(v, path);
  }
}

function credentialError(at: string) {
  return invalidParams(
    `agent setting \`${at}\` looks like a credential; the Claude agent accepts none. ` +
      "Sign in by running `claude` in a terminal.",
  );
}
