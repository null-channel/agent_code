// The model and effort pickers of a new session, on a project's page and in the new-session
// dialog: small selects labelled as the agent labels them, like those of an open session,
// but nothing is called until the session is created with what they hold.

import type { AgentInfo } from "@agentcode/protocol";
import { useId, useState } from "react";
import { Button } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { revealPlain } from "../../common/text/reveal";
import {
  type StartPickers as Pickers,
  type StartChoice,
  type StartPicker,
  startPickers,
} from "./start-config";
import { rememberedStart, rememberStart } from "./start-memory";

export interface StartConfigState {
  readonly pickers: Pickers;
  readonly pick: (key: "model" | "effort", value: string) => void;
  /** Call once the session was created with `pickers.config`: remembers what was chosen. */
  readonly remember: () => void;
  readonly typeModel: (value: string) => void;
  readonly probeMessage: string | undefined;
}

/** The pickers for a new session of `agent`; picks for another agent are dropped. */
export function useStartConfig(agent: AgentInfo | undefined): StartConfigState {
  const id = agent?.id ?? "";
  const [state, setState] = useState<{ agent: string; picked: StartChoice }>({
    agent: id,
    picked: {},
  });
  const picked = state.agent === id ? state.picked : {};
  const pickers = startPickers(agent, picked, id === "" ? undefined : rememberedStart(id));
  return {
    pickers,
    pick: (key, value) =>
      setState({
        agent: id,
        picked: { ...picked, [key]: value, ...(key === "model" ? { manualModel: undefined } : {}) },
      }),
    typeModel: (value) => setState({ agent: id, picked: { ...picked, manualModel: value } }),
    probeMessage: agent?.probe?.message ?? undefined,
    remember: () => {
      if (id !== "") rememberStart(id, pickers.chosen);
    },
  };
}

/**
 * The pickers the agent offers, or nothing. With `className` they are wrapped in a `div`
 * with it (a row of their own); without, they join the row they are put in.
 */
export function StartPickers({
  state,
  disabled,
  className,
}: {
  readonly state: StartConfigState;
  readonly disabled: boolean;
  readonly className?: string;
}) {
  const { model, effort } = state.pickers;
  if (model === null && effort === null) return null;
  const pickers = (
    <>
      {model?.text ? (
        <TextModelPicker picker={model} state={state} disabled={disabled} />
      ) : model !== null ? (
        <OnePicker
          kind="model"
          picker={model}
          disabled={disabled}
          onPick={(v) => state.pick("model", v)}
        />
      ) : null}
      {effort !== null ? (
        <OnePicker
          kind="effort"
          picker={effort}
          disabled={disabled}
          onPick={(v) => state.pick("effort", v)}
        />
      ) : null}
    </>
  );
  return className !== undefined ? <div className={className}>{pickers}</div> : pickers;
}

const UNSET = "__default";

function OnePicker({
  kind,
  picker,
  disabled,
  onPick,
}: {
  readonly kind: string;
  readonly picker: StartPicker;
  readonly disabled: boolean;
  readonly onPick: (value: string) => void;
}) {
  const id = useId();
  // By place in the list: a value could be spelled like the "Default" entry.
  const index = picker.choices.findIndex((c) => c.value === picker.value);
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5" data-start-picker={kind}>
      <label htmlFor={id} className="text-xs text-muted">
        {revealPlain(picker.label)}
      </label>
      <select
        id={id}
        value={index === -1 ? UNSET : String(index)}
        disabled={disabled}
        className={cx(
          "h-7 max-w-56 rounded-md border border-line bg-surface px-1.5 text-xs text-fg",
          "focus:outline-2 focus:outline-accent",
        )}
        onChange={(e) => {
          const choice = picker.choices[Number(e.target.value)];
          if (choice !== undefined) onPick(choice.value);
        }}
      >
        {index === -1 ? <option value={UNSET}>Default</option> : null}
        {picker.choices.map((c, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: an agent may list a value twice.
          <option key={i} value={String(i)}>
            {revealPlain(c.label)}
          </option>
        ))}
      </select>
    </span>
  );
}

function TextModelPicker({
  picker,
  state,
  disabled,
}: {
  readonly picker: StartPicker;
  readonly state: StartConfigState;
  readonly disabled: boolean;
}) {
  const id = useId();
  const index = picker.choices.findIndex((choice) => choice.value === picker.value);
  const hasChoices = picker.choices.length > 0;
  const manual = !hasChoices || picker.text?.manual === true;
  const fieldClass =
    "h-7 max-w-56 rounded-md border border-line bg-surface px-1.5 text-xs text-fg focus:outline-2 focus:outline-accent";
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1.5" data-start-picker="model">
      <label htmlFor={id} className="text-xs text-muted">
        {revealPlain(picker.label)}
      </label>
      {manual ? (
        <input
          id={id}
          value={picker.text?.input ?? ""}
          onChange={(event) => state.typeModel(event.target.value)}
          placeholder="provider/model"
          required={picker.text?.required}
          aria-invalid={picker.text?.input !== "" && picker.value === null}
          disabled={disabled}
          className={fieldClass}
        />
      ) : (
        <select
          id={id}
          value={index < 0 ? "" : String(index)}
          disabled={disabled}
          className={fieldClass}
          onChange={(event) => {
            const value = event.target.value;
            if (value === "manual") {
              state.typeModel("");
            } else if (value !== "") {
              const choice = picker.choices[Number(value)];
              if (choice) state.pick("model", choice.value);
            }
          }}
        >
          <option value="" disabled>
            {picker.value === null || index >= 0 ? "Choose a model" : revealPlain(picker.value)}
          </option>
          {picker.choices.map((choice, index) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: an agent may list a value twice.
            <option key={index} value={String(index)}>
              {revealPlain(choice.value)}
            </option>
          ))}
          <option value="manual">Enter model ID…</option>
        </select>
      )}
      {manual && hasChoices ? (
        <Button type="button" disabled={disabled} onClick={() => state.pick("model", "")}>
          Browse models
        </Button>
      ) : null}
      {!hasChoices || state.probeMessage ? (
        <span className="text-xs text-muted">
          {state.probeMessage
            ? revealPlain(state.probeMessage)
            : "Configure a provider in Settings → Model Servers, or enter a model ID manually."}
        </span>
      ) : null}
    </div>
  );
}
