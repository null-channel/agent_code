// The model and reasoning effort a new session starts on, before it exists: what the agent
// offers (`AgentInfo.config` options `model` and `effort`, and `AgentInfo.models`), what was
// picked on the page, and what this browser remembers for the agent. Pure: the pickers and
// the memory are elsewhere (`StartPickers.tsx`, `start-memory.ts`).
//
// Only a pick or a remembered value is sent with `session/create`; what the pickers show
// when nothing was chosen is the agent's own default, which the server applies anyway.

import type { AgentInfo, ConfigOption, ModelInfo, SessionConfig } from "@agentcode/protocol";

/** What a person chose (or this browser remembers) for a new session of one agent. */
export interface StartChoice {
  readonly model?: string;
  readonly effort?: string;
}

export interface StartOption {
  readonly value: string;
  readonly label: string;
}

/** One picker: its label, its choices and the value shown (null: "Default", the agent decides). */
export interface StartPicker {
  readonly label: string;
  readonly choices: readonly StartOption[];
  readonly value: string | null;
  /** Whether the value is a pick or remembered, and so is sent. */
  readonly chosen: boolean;
}

export interface StartPickers {
  readonly model: StartPicker | null;
  readonly effort: StartPicker | null;
  /** What `session/create` carries as `config`, or undefined for no `config` at all. */
  readonly config: SessionConfig | undefined;
}

/** The agent's `select` option `key`, whatever its choices. */
function option(agent: AgentInfo, key: string): ConfigOption | undefined {
  return agent.config.find((o) => o.key === key && o.kind === "select");
}

function stringChoices(o: ConfigOption | undefined): StartOption[] {
  const out: StartOption[] = [];
  for (const c of o?.choices ?? []) {
    if (typeof c.value === "string") out.push({ value: c.value, label: c.label });
  }
  return out;
}

function offers(choices: readonly StartOption[], value: string | undefined): value is string {
  return value !== undefined && choices.some((c) => c.value === value);
}

/** The value shown: a pick, else a remembered value, else `fallback`, when each is offered. */
function shown(
  choices: readonly StartOption[],
  picked: string | undefined,
  remembered: string | undefined,
  fallback: string | undefined,
): { value: string | null; chosen: boolean } {
  if (offers(choices, picked)) return { value: picked, chosen: true };
  if (offers(choices, remembered)) return { value: remembered, chosen: true };
  if (offers(choices, fallback)) return { value: fallback, chosen: false };
  return { value: null, chosen: false };
}

function modelChoices(agent: AgentInfo, o: ConfigOption | undefined): StartOption[] {
  const fromOption = stringChoices(o);
  if (fromOption.length > 0) return fromOption;
  return agent.models.map((m) => ({ value: m.id, label: m.name ?? m.id }));
}

/** The model the agent starts on when none is set, when it says. */
function defaultModel(agent: AgentInfo, o: ConfigOption | undefined): string | undefined {
  if (typeof o?.default === "string") return o.default;
  return agent.models.find((m) => m.default)?.id;
}

/** The efforts offered with `model` (undefined: not in `models`, or no model picker). */
function effortChoices(o: ConfigOption | undefined, model: ModelInfo | undefined): StartOption[] {
  const fromOption = stringChoices(o);
  if (model === undefined) return fromOption;
  return model.efforts.map((e) => ({
    value: e,
    label: fromOption.find((c) => c.value === e)?.label ?? e,
  }));
}

/**
 * The pickers for a new session of `agent` and what is sent: `picked` on this page, else
 * `remembered` for the agent, else the agent's defaults (shown, not sent).
 */
export function startPickers(
  agent: AgentInfo | undefined,
  picked: StartChoice,
  remembered: StartChoice | undefined,
): StartPickers {
  if (agent === undefined) return { model: null, effort: null, config: undefined };
  const modelOption = option(agent, "model");
  const effortOption = option(agent, "effort");

  const mChoices = modelChoices(agent, modelOption);
  const agentDefault = defaultModel(agent, modelOption);
  let model: StartPicker | null = null;
  if (mChoices.length > 0) {
    const s = shown(mChoices, picked.model, remembered?.model, agentDefault);
    model = { label: modelOption?.label || "Model", choices: mChoices, ...s };
  }

  // The model shown, as `models` describes it (undefined: not listed there, or no picker).
  const modelValue = model?.value ?? null;
  const info = modelValue === null ? undefined : agent.models.find((m) => m.id === modelValue);
  const eChoices = effortChoices(effortOption, info);
  // The `effort` option's default is the default model's: only then is it the one shown.
  const onDefaultModel = modelValue === null || modelValue === agentDefault;
  const effortDefault =
    onDefaultModel && typeof effortOption?.default === "string" ? effortOption.default : undefined;
  let effort: StartPicker | null = null;
  if (eChoices.length > 0) {
    const s = shown(eChoices, picked.effort, remembered?.effort, effortDefault);
    effort = { label: effortOption?.label || "Effort", choices: eChoices, ...s };
  }

  const config: { model?: string; effort?: string } = {};
  if (model?.chosen === true && model.value !== null) config.model = model.value;
  if (effort?.chosen === true && effort.value !== null) config.effort = effort.value;
  return {
    model,
    effort,
    config: Object.keys(config).length > 0 ? config : undefined,
  };
}
