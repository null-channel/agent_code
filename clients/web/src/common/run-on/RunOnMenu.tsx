// "Run on": the computer a new session starts on, a small select like the agent's and the
// model's. Shown only when there is more than one computer to choose from; a computer
// without a checkout of the repository yet says "will clone".

import { useId } from "react";
import { cx } from "../components/cx";
import { choiceValue, type RunOn } from "./run-on";

export function RunOnMenu({
  runOn,
  disabled,
  onPicked,
}: {
  readonly runOn: RunOn;
  readonly disabled: boolean;
  /** After a pick, for the caller to clear what was about the previous computer. */
  readonly onPicked?: () => void;
}) {
  const id = useId();
  const { choices, choice } = runOn;
  if (choices.length < 2 || choice === undefined) return null;
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5" data-testid="run-on">
      <label htmlFor={id} className="text-xs text-muted">
        Run on
      </label>
      <select
        id={id}
        value={choiceValue(choice)}
        disabled={disabled}
        className={cx(
          "h-7 max-w-56 rounded-md border border-line bg-surface px-1.5 text-xs text-fg",
          "focus:outline-2 focus:outline-accent",
        )}
        onChange={(e) => {
          const next = choices.find((c) => choiceValue(c) === e.target.value);
          if (next === undefined) return;
          runOn.pick(next.machineId);
          onPicked?.();
        }}
      >
        {choices.map((c) => (
          <option key={choiceValue(c)} value={choiceValue(c)}>
            {runOn.nameOf(c)}
            {c.member === null ? " (will clone)" : ""}
          </option>
        ))}
      </select>
    </span>
  );
}
