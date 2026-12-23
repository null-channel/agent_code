// Model, effort and permission mode pickers. Each offers exactly what the session's
// capabilities list (`config` options of kind `select`, and `permission_modes`), applies a
// choice with `session/set_config` and says when it takes effect. Full access asks first.

import type {
  Capabilities,
  ConfigEffect,
  ConfigOption,
  ConfigValue,
  SessionConfig,
  SessionId,
} from "@agentcode/protocol";
import { useEffect, useId, useState } from "react";
import { Button, cx, Dialog } from "../../common";
import { own } from "../../common/lookup";
import type { Call } from "../../extensions/types";
import { describeError } from "./errors";

const MODE_LABELS: Readonly<Record<string, string>> = {
  ask: "Ask",
  accept_edits: "Accept edits",
  plan: "Plan",
  auto: "Auto",
  full_access: "Full access",
};

/** The display name of a permission mode; an unknown mode is shown as it is. */
export function modeLabel(mode: string): string {
  return own(MODE_LABELS, mode) ?? mode;
}

/** When a change takes effect, in words. An unknown effect counts as needing a restart. */
export function effectText(effect: ConfigEffect): string {
  switch (effect) {
    case "immediate":
      return "applied now";
    case "next_turn":
      return "applies from the next turn";
    default:
      return "applies after the agent restarts, between turns";
  }
}

interface Choice {
  readonly value: ConfigValue;
  readonly label: string;
}

interface PickerSpec {
  readonly key: string;
  readonly label: string;
  readonly choices: readonly Choice[];
  readonly current: ConfigValue | undefined;
}

/** A `select` config option with choices, by key, or undefined when not offered. */
function selectOption(caps: Capabilities, key: string): ConfigOption | undefined {
  return caps.config.find(
    (o) => o.key === key && o.kind === "select" && (o.choices?.length ?? 0) > 0,
  );
}

/** The pickers the capabilities offer, in display order. */
export function pickerSpecs(caps: Capabilities, config: SessionConfig): PickerSpec[] {
  const out: PickerSpec[] = [];
  for (const key of ["model", "effort"] as const) {
    const option = selectOption(caps, key);
    if (option === undefined) continue;
    out.push({
      key,
      label: option.label,
      choices: (option.choices ?? []).map((c) => ({ value: c.value, label: c.label })),
      current: config[key] ?? option.default,
    });
  }
  if (caps.permission_modes.length > 0) {
    out.push({
      key: "permission_mode",
      label: "Mode",
      choices: caps.permission_modes.map((m) => ({ value: m, label: modeLabel(m) })),
      current: config.permission_mode ?? "ask",
    });
  }
  return out;
}

const UNSET = "__unset";
const CURRENT = "__current";

export function Pickers({
  sessionId,
  capabilities,
  config,
  call,
  disabled,
}: {
  readonly sessionId: SessionId;
  readonly capabilities: Capabilities;
  readonly config: SessionConfig;
  readonly call: Call;
  readonly disabled: boolean;
}) {
  const specs = pickerSpecs(capabilities, config);
  const [pending, setPending] = useState<Record<string, ConfigValue>>({});
  const [notes, setNotes] = useState<Record<string, { text: string; error: boolean }>>({});
  const [confirm, setConfirm] = useState<{ key: string; value: ConfigValue } | null>(null);
  // A value the server accepted, shown until the session's config reports a change.
  const [applied, setApplied] = useState<Record<string, ConfigValue>>({});
  const currents = JSON.stringify(specs.map((s) => [s.key, s.current ?? null]));
  // biome-ignore lint/correctness/useExhaustiveDependencies: clears when the config changes.
  useEffect(() => setApplied({}), [currents]);

  if (specs.length === 0) return null;

  const apply = async (spec: { key: string; label: string }, value: ConfigValue) => {
    setPending((p) => ({ ...p, [spec.key]: value }));
    setNotes(({ [spec.key]: _, ...rest }) => rest);
    try {
      const result = await call("session/set_config", {
        session_id: sessionId,
        key: spec.key,
        value,
      });
      setApplied((a) => ({ ...a, [spec.key]: value }));
      setNotes((n) => ({
        ...n,
        [spec.key]: { text: `${spec.label}: ${effectText(result.effect)}.`, error: false },
      }));
    } catch (error) {
      setNotes((n) => ({
        ...n,
        [spec.key]: { text: `${spec.label} not changed: ${describeError(error)}`, error: true },
      }));
    } finally {
      setPending(({ [spec.key]: _, ...rest }) => rest);
    }
  };

  const choose = (spec: PickerSpec, value: ConfigValue) => {
    // Provider-qualified choices can send the existing conversation to a
    // different service. Switching models on the same provider stays inline.
    const current = applied[spec.key] ?? spec.current;
    if (
      spec.key === "model" &&
      typeof current === "string" &&
      typeof value === "string" &&
      current.includes("/") &&
      value.includes("/") &&
      current.split("/")[0] !== value.split("/")[0]
    ) {
      setConfirm({ key: spec.key, value });
      return;
    }
    if (spec.key === "permission_mode" && value === "full_access") {
      setConfirm({ key: spec.key, value });
      return;
    }
    void apply(spec, value);
  };

  const noteList = Object.entries(notes);
  return (
    <>
      {specs.map((spec) => (
        <Picker
          key={spec.key}
          spec={spec}
          shown={
            spec.key in pending
              ? pending[spec.key]
              : spec.key in applied
                ? applied[spec.key]
                : spec.current
          }
          disabled={disabled || spec.key in pending}
          onChoose={(value) => choose(spec, value)}
        />
      ))}
      {noteList.length > 0 ? (
        <div className="basis-full text-xs" role="status" data-testid="config-notes">
          {noteList.map(([key, note]) => (
            <p key={key} className={note.error ? "text-danger" : "text-muted"}>
              {note.text}
            </p>
          ))}
        </div>
      ) : null}
      <Dialog
        open={confirm?.key === "model"}
        onClose={() => setConfirm(null)}
        title="Switch model providers?"
        footer={
          <>
            <Button onClick={() => setConfirm(null)}>Cancel</Button>
            <Button
              variant="primary"
              disabled={disabled}
              onClick={() => {
                if (confirm?.key === "model")
                  void apply({ key: "model", label: "Model" }, confirm.value);
                setConfirm(null);
              }}
            >
              Switch provider
            </Button>
          </>
        }
      >
        <p className="text-sm break-words">
          From the next prompt, <strong>{String(confirm?.value ?? "")}</strong> will receive this
          conversation’s context, including earlier prompts and tool results. Start a new session to
          keep that history private.
        </p>
      </Dialog>
      <Dialog
        open={confirm?.key === "permission_mode"}
        onClose={() => setConfirm(null)}
        title="Give the agent full access?"
        description="In full access the agent edits files and runs commands without asking."
        footer={
          <>
            <Button onClick={() => setConfirm(null)}>Cancel</Button>
            <Button
              variant="danger"
              onClick={() => {
                const c = confirm;
                setConfirm(null);
                if (c !== null) void apply({ key: c.key, label: "Mode" }, c.value);
              }}
            >
              Allow full access
            </Button>
          </>
        }
      >
        <p className="text-sm">
          Nothing will stop for your approval until you choose another mode. Use it only in a
          workspace you can afford to lose, such as a worktree.
        </p>
      </Dialog>
    </>
  );
}

function Picker({
  spec,
  shown,
  disabled,
  onChoose,
}: {
  readonly spec: PickerSpec;
  readonly shown: ConfigValue | undefined;
  readonly disabled: boolean;
  readonly onChoose: (value: ConfigValue) => void;
}) {
  const id = useId();
  const index = spec.choices.findIndex((c) => c.value === shown);
  const selected = shown === undefined ? UNSET : index === -1 ? CURRENT : String(index);
  return (
    <span className="inline-flex items-center gap-1 text-xs" data-picker={spec.key}>
      <label htmlFor={id} className="text-muted">
        {spec.label}
      </label>
      <select
        id={id}
        value={selected}
        disabled={disabled}
        className={cx(
          "h-7 max-w-44 rounded-md border border-line bg-surface px-1.5 text-xs text-fg",
          "focus:outline-2 focus:outline-accent",
        )}
        onChange={(e) => {
          const choice = spec.choices[Number(e.target.value)];
          if (choice !== undefined) onChoose(choice.value);
        }}
      >
        {shown === undefined ? <option value={UNSET}>Default</option> : null}
        {index === -1 && shown !== undefined ? (
          <option value={CURRENT}>{String(shown)}</option>
        ) : null}
        {spec.choices.map((c, i) => (
          <option key={String(c.value)} value={String(i)}>
            {c.label}
          </option>
        ))}
      </select>
    </span>
  );
}
