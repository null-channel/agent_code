// Sandbox expansions use the ordinary permission response. Only this option
// accepts a duration in the note. Omitting the note selects this session.
import type { PermissionOption, Resolution } from "@agentcode/protocol";
import { useState } from "react";
import { inputClass } from "../../common";

export function temporary(option: PermissionOption) {
  return option.kind === "allow_session" && option.id === "access.temporary";
}

export function useAccessDuration() {
  const [choice, setChoice] = useState("session");
  const [custom, setCustom] = useState("");
  const minutes = choice === "custom" ? custom : choice;
  const valid =
    minutes === "session" || (/^[1-9][0-9]*$/.test(minutes) && Number(minutes) <= 4294967295);
  const resolution = (option: PermissionOption): Resolution => ({
    type: "option",
    option_id: option.id,
    ...(temporary(option) && minutes !== "session" ? { note: `minutes=${minutes}` } : {}),
  });
  return { choice, setChoice, custom, setCustom, valid, resolution };
}

export function AccessDuration({
  duration,
  disabled,
}: {
  duration: ReturnType<typeof useAccessDuration>;
  disabled: boolean;
}) {
  return (
    <div className="flex flex-col gap-1.5 text-sm">
      <label className="flex flex-wrap items-center gap-2">
        Temporary access
        <select
          className={inputClass}
          value={duration.choice}
          disabled={disabled}
          onChange={(e) => duration.setChoice(e.target.value)}
        >
          <option value="session">This session</option>
          <option value="15">15 minutes</option>
          <option value="60">1 hour</option>
          <option value="240">4 hours</option>
          <option value="custom">Custom duration</option>
        </select>
      </label>
      {duration.choice === "custom" ? (
        <label className="flex items-center gap-2">
          Minutes
          <input
            className={inputClass}
            type="number"
            min={1}
            step={1}
            disabled={disabled}
            aria-invalid={!duration.valid}
            value={duration.custom}
            onChange={(e) => duration.setCustom(e.target.value)}
          />
        </label>
      ) : null}
      <p className="text-xs text-muted">
        {duration.choice === "session"
          ? "Ends when the session is deleted or the daemon restarts."
          : "Time starts at approval. Expiry stops the worker, including any running turn."}
      </p>
    </div>
  );
}
