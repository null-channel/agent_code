// The model and reasoning effort a new session starts on, before it exists: what the agent
// offers (`AgentInfo.config` options `model` and `effort`, and `AgentInfo.models`), what was
// picked on the page, and what this browser remembers for the agent. Pure: the pickers and
// the memory are elsewhere (`StartPickers.tsx`, `start-memory.ts`).
//
// What a picker shows is what `session/create` carries: a pick, a remembered value, or the
// agent's default, sent like the others. A default that is only shown can differ from what
// the agent starts on (its own configuration decides, and the server's knowledge of it can be
// old), and then the page says one model while the session runs another. Only a picker on
// "Default" sends nothing and leaves the choice to the agent. Picks and remembered values are
// remembered for the agent; a default is not, so the agent's default is followed when it
// changes.

import type { AgentInfo, ConfigOption, ModelInfo, SessionConfig } from "@agentcode/protocol";

/** What a person chose (or this browser remembers) for a new session of one agent. */
export interface StartChoice {
  readonly model?: string;
  readonly manualModel?: string | undefined;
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
  /** Whether the value is a pick or remembered (and is remembered), not the agent's default. */
  readonly chosen: boolean;
  readonly text?: { readonly input: string; readonly required: boolean; readonly manual: boolean };
}

export interface StartPickers {
  readonly model: StartPicker | null;
  readonly effort: StartPicker | null;
  /**
   * What `session/create` carries as `config`: every value shown. Undefined, for no `config`
   * at all, when no picker shows a value.
   */
  readonly config: SessionConfig | undefined;
  /** The part of `config` that was picked or remembered: what is remembered for the agent. */
  readonly chosen: StartChoice | undefined;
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
 * `remembered` for the agent, else the agent's defaults.
 */
export function startPickers(
  agent: AgentInfo | undefined,
  picked: StartChoice,
  remembered: StartChoice | undefined,
): StartPickers {
  if (agent === undefined) {
    return { model: null, effort: null, config: undefined, chosen: undefined };
  }
  const textModel = agent.config.find((o) => o.key === "model" && o.kind === "text");
  const modelOption = textModel ?? option(agent, "model");
  const effortOption = option(agent, "effort");

  const mChoices = modelChoices(agent, modelOption);
  const agentDefault = textModel
    ? typeof textModel.default === "string" && textModel.default.trim()
      ? textModel.default.trim()
      : undefined
    : defaultModel(agent, modelOption);
  let model: StartPicker | null = null;
  if (textModel) {
    const selection =
      picked.model === undefined
        ? shown(mChoices, undefined, remembered?.model, undefined)
        : shown(mChoices, picked.model, undefined, undefined);
    const input =
      picked.manualModel ??
      selection.value ??
      (picked.model === undefined ? agentDefault : "") ??
      "";
    const trimmed = input.trim();
    const value = offers(mChoices, trimmed) || /^[^/\s]+\/\S+$/.test(trimmed) ? trimmed : null;
    model = {
      label: textModel.label || "Model",
      choices: mChoices,
      text: {
        input,
        required: agentDefault === undefined || trimmed !== "",
        manual: picked.manualModel !== undefined,
      },
      value,
      chosen: picked.manualModel !== undefined || selection.chosen,
    };
  } else if (mChoices.length > 0) {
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
  const chosen: { model?: string; effort?: string } = {};
  if (model !== null && model.value !== null) {
    config.model = model.value;
    if (model.chosen) chosen.model = model.value;
  }
  if (effort !== null && effort.value !== null) {
    config.effort = effort.value;
    if (effort.chosen) chosen.effort = effort.value;
  }
  return {
    model,
    effort,
    config: Object.keys(config).length > 0 ? config : undefined,
    chosen: Object.keys(chosen).length > 0 ? chosen : undefined,
  };
}

/** Whether the model field prevents creating a session. */
export function blocksSessionStart(pickers: StartPickers): boolean {
  return pickers.model?.text?.required === true && pickers.model.value === null;
}
