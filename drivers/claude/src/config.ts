// Capabilities, config options and permission modes of the Claude agent.

import { invalidParams, unsupported } from "@agentcode/driver-sdk";
import type {
  Capabilities,
  ConfigOption,
  ConfigValue,
  ModelInfo,
  PermissionMode,
  SessionConfig,
  SlashCommand,
} from "@agentcode/protocol";
import type {
  ModelInfo as SdkModelInfo,
  PermissionMode as SdkPermissionMode,
  SlashCommand as SdkSlashCommand,
} from "@anthropic-ai/claude-agent-sdk";

/** Our permission modes and the SDK modes that enforce them natively. */
const TO_SDK: Record<string, SdkPermissionMode> = {
  ask: "default",
  accept_edits: "acceptEdits",
  plan: "plan",
  auto: "auto",
  full_access: "bypassPermissions",
};

/** The modes the Claude agent enforces natively. */
export const PERMISSION_MODES: PermissionMode[] = [
  "ask",
  "accept_edits",
  "plan",
  "auto",
  "full_access",
];

/** Our mode as the SDK's. Throws `unsupported` (`permission_mode`) for a mode we do not enforce. */
export function toSdkMode(mode: PermissionMode): SdkPermissionMode {
  const sdk = TO_SDK[mode];
  if (sdk === undefined) throw unsupported("permission_mode");
  return sdk;
}

/** The SDK's mode as ours; `undefined` for one with no equivalent (`dontAsk`). */
export function fromSdkMode(mode: SdkPermissionMode | undefined): PermissionMode | undefined {
  for (const [ours, sdk] of Object.entries(TO_SDK)) if (sdk === mode) return ours;
  return undefined;
}

/** An SDK model as a protocol model. */
export function toModelInfo(m: SdkModelInfo): ModelInfo {
  const info: ModelInfo = {
    id: m.value,
    default: m.value === "default",
    efforts: m.supportedEffortLevels ?? [],
  };
  if (m.displayName !== "") info.name = m.displayName;
  return info;
}

/** Efforts the model accepts; every effort any model offers when the model is not listed. */
export function effortsFor(models: readonly SdkModelInfo[], model: string | undefined): string[] {
  const found = models.find((m) => m.value === (model ?? "default"));
  if (found !== undefined) return found.supportedEffortLevels ?? [];
  const all = new Set<string>();
  for (const m of models) for (const e of m.supportedEffortLevels ?? []) all.add(e);
  return [...all];
}

/** The config options for the current model. */
export function configOptions(
  models: readonly SdkModelInfo[],
  model: string | undefined,
): ConfigOption[] {
  const options: ConfigOption[] = [];
  if (models.length > 0) {
    options.push({
      key: "model",
      kind: "select",
      label: "Model",
      choices: models.map((m) => {
        const choice: { label: string; value: ConfigValue; description?: string } = {
          label: m.displayName || m.value,
          value: m.value,
        };
        if (m.description !== "") choice.description = m.description;
        return choice;
      }),
    });
  }
  const efforts = effortsFor(models, model);
  if (efforts.length > 0) {
    options.push({
      key: "effort",
      kind: "select",
      label: "Effort",
      choices: efforts.map((e) => ({ label: e, value: e })),
    });
  }
  options.push({
    key: "permission_mode",
    kind: "select",
    label: "Permissions",
    default: "ask",
    choices: [
      { label: "Ask", value: "ask", description: "Ask before edits and commands." },
      {
        label: "Accept edits",
        value: "accept_edits",
        description: "Edits are allowed; commands still ask.",
      },
      { label: "Plan", value: "plan", description: "Read-only: propose, change nothing." },
      { label: "Auto", value: "auto", description: "Claude's own classifier decides." },
      { label: "Full access", value: "full_access", description: "No prompts." },
    ],
  });
  return options;
}

/** Slash commands as the protocol lists them. */
export function toCommands(commands: readonly SdkSlashCommand[]): SlashCommand[] {
  return commands.map((c) => {
    const out: SlashCommand = { name: c.name.replace(/^\//, "") };
    if (c.description !== "") out.description = c.description;
    return out;
  });
}

/** What a Claude session can do. */
export function claudeCapabilities(params: {
  models: readonly SdkModelInfo[];
  commands: readonly SdkSlashCommand[];
  model: string | undefined;
  fileCheckpointing: boolean;
}): Capabilities {
  return {
    commands: toCommands(params.commands),
    config: configOptions(params.models, params.model),
    cost: "cumulative",
    fork: true,
    images: true,
    mcp_passthrough: true,
    permission_modes: PERMISSION_MODES,
    plan: true,
    questions: true,
    rate_limits: true,
    reasoning: "summary",
    resume: true,
    rewind: params.fileCheckpointing ? "conversation_and_files" : "conversation",
    steer: true,
    subagents: true,
    system_prompt: "append",
    usage: "per_model",
  };
}

/** Checks a `set_config` value against the options; returns it as a string. */
export function checkConfigValue(
  options: readonly ConfigOption[],
  key: string,
  value: ConfigValue,
): string {
  const option = options.find((o) => o.key === key);
  if (option === undefined) {
    throw key === "permission_mode" ? unsupported("permission_mode") : unsupported("config");
  }
  if (typeof value !== "string") throw invalidParams(`\`${key}\` takes a string`);
  const choices = option.choices ?? [];
  if (choices.length > 0 && !choices.some((c) => c.value === value)) {
    if (key === "permission_mode") throw unsupported("permission_mode");
    throw invalidParams(`\`${value}\` is not a choice for \`${key}\``);
  }
  return value;
}

/** A copy of a session config. */
export function copyConfig(config: SessionConfig): SessionConfig {
  const out: SessionConfig = { ...config };
  if (config.options !== undefined) out.options = { ...config.options };
  return out;
}
