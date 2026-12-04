// The model and effort pickers of a new session, on a project's page and in the new-session
// dialog: small selects labelled as the agent labels them, like those of an open session,
// but nothing is called until the session is created with what they hold.

import type { AgentInfo } from "@agentcode/protocol";
import { useId, useState } from "react";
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
  /** Call once the session was created with `pickers.config`: remembers it for the agent. */
  readonly remember: () => void;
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
    pick: (key, value) => setState({ agent: id, picked: { ...picked, [key]: value } }),
    remember: () => {
      if (id !== "") rememberStart(id, pickers.config);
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
      {model !== null ? (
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
