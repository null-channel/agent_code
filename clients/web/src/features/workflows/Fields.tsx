import { Button, cx, IconButton, SelectField, TextAreaField, TextField } from "../../common";
import { type Condition, events, type Hook, type Policy, policies } from "./model";

const descriptions: Record<Policy, string> = {
  commit_and_push: "Only when a manual push creates a commit.",
  manual: "Include pushes of existing commits.",
  all: "Include pushes after each turn.",
  never: "Keep the session open after every push.",
};

export function ArchiveFields({
  value,
  change,
}: {
  value: Policy;
  change: (value: Policy) => void;
}) {
  return (
    <fieldset>
      <legend className="mb-3 font-medium">When should a push archive the session?</legend>
      <div className="grid gap-2 @lg:grid-cols-2">
        {(Object.keys(policies) as Policy[]).map((policy) => (
          <label
            key={policy}
            className={cx(
              "flex cursor-pointer items-start gap-2.5 rounded-md border p-3",
              value === policy ? "border-accent/60 bg-accent/5" : "border-line hover:bg-raised",
            )}
          >
            <input
              type="radio"
              name="policy"
              className="mt-1 accent-accent"
              checked={value === policy}
              onChange={() => change(policy)}
            />
            <span>
              <span className="block font-medium">{policies[policy]}</span>
              <span className="text-xs text-muted">{descriptions[policy]}</span>
            </span>
          </label>
        ))}
      </div>
      <p className="mt-3 text-xs text-muted">
        Branch pushes and open pull requests stay visible until a fetch confirms the commit reached
        origin/main. Pending requests and new work keep the session open.
      </p>
    </fieldset>
  );
}

interface FieldsProps {
  hook: Hook;
  change: (hook: Hook) => void;
}

export function TriggerFields({ hook, change }: FieldsProps) {
  const all = hook.on.includes("*");
  return (
    <fieldset>
      <legend className="font-medium">Run once for any selected event</legend>
      <label className="my-3 flex cursor-pointer items-center gap-2">
        <input
          type="checkbox"
          className="accent-accent"
          checked={all}
          onChange={() => change({ ...hook, on: all ? [] : ["*"] })}
        />
        All events
      </label>
      <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,12rem),1fr))] gap-1">
        {events.map((name) => {
          const selected = hook.on.includes(name);
          return (
            <label
              key={name}
              className={cx(
                "flex items-center gap-2 rounded-md px-2 py-1.5 font-mono text-xs",
                selected && "bg-accent/10 text-accent",
                all ? "text-muted" : "cursor-pointer hover:bg-raised",
              )}
            >
              <input
                type="checkbox"
                className="accent-accent"
                checked={selected || all}
                disabled={all}
                onChange={() =>
                  change({
                    ...hook,
                    on: selected ? hook.on.filter((n) => n !== name) : [...hook.on, name],
                  })
                }
              />
              {name}
            </label>
          );
        })}
      </div>
      {(all || hook.on.includes("item.delta")) && (
        <p className="mt-2 text-xs text-warn">
          Streaming deltas can start many processes. Events may contain prompts and tool output.
        </p>
      )}
    </fieldset>
  );
}

export function ConditionFields({ hook, change }: FieldsProps) {
  const update = (index: number, next: Condition) =>
    change({ ...hook, when: hook.when.with(index, next) });
  const add = (condition: Condition) => change({ ...hook, when: [...hook.when, condition] });
  const canSuggest = (event: string, pointer: string) =>
    hook.on.includes(event) && !hook.when.some((c) => c.pointer === pointer);
  return (
    <div className="grid gap-3">
      <p className="font-medium">All conditions must match</p>
      <p className="text-xs text-muted">
        Each JSON pointer must exist and equal the value with the selected type. Leave this step
        empty to accept every selected event.
      </p>
      {hook.when.map((c, i) => (
        <div
          // biome-ignore lint/suspicious/noArrayIndexKey: controlled fields are addressed by their position.
          key={i}
          className="grid min-w-0 grid-cols-[1fr_auto] items-start gap-2 @2xl:grid-cols-[1.5fr_7rem_1fr_auto]"
        >
          <div className="col-span-2 min-w-0 @2xl:col-span-1">
            <TextField
              label={`JSON pointer ${i + 1}`}
              value={c.pointer}
              placeholder="/data/turn/status"
              className="font-mono"
              onChange={(e) => update(i, { ...c, pointer: e.target.value })}
            />
          </div>
          <SelectField
            label={`Type ${i + 1}`}
            value={c.kind}
            onChange={(e) => {
              const kind = e.target.value as Condition["kind"];
              update(i, {
                ...c,
                kind,
                value: kind === "boolean" && c.value !== "false" ? "true" : c.value,
              });
            }}
          >
            <option value="string">String</option>
            <option value="number">Number</option>
            <option value="boolean">Boolean</option>
          </SelectField>
          <div className="row-start-3 min-w-0 @2xl:row-auto">
            {c.kind === "boolean" ? (
              <SelectField
                label={`Equals ${i + 1}`}
                value={c.value}
                onChange={(e) => update(i, { ...c, value: e.target.value })}
              >
                <option>true</option>
                <option>false</option>
              </SelectField>
            ) : (
              <TextAreaField
                rows={1}
                label={`Equals ${i + 1}`}
                value={c.value}
                onChange={(e) => update(i, { ...c, value: e.target.value })}
              />
            )}
          </div>
          <IconButton
            className="mt-6"
            icon="trash"
            label={`Remove condition ${i + 1}`}
            onClick={() => change({ ...hook, when: hook.when.filter((_, j) => j !== i) })}
          />
        </div>
      ))}
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          icon="plus"
          onClick={() => add({ pointer: "", kind: "string", value: "" })}
        >
          Add condition
        </Button>
        {canSuggest("turn.completed", "/data/turn/status") && (
          <Button
            size="sm"
            icon="plus"
            onClick={() =>
              add({ pointer: "/data/turn/status", kind: "string", value: "completed" })
            }
          >
            Successful turns only
          </Button>
        )}
        {canSuggest("workspace.pushed", "/data/pushed") && (
          <Button
            size="sm"
            icon="plus"
            onClick={() => add({ pointer: "/data/pushed", kind: "boolean", value: "true" })}
          >
            Sent work only
          </Button>
        )}
      </div>
    </div>
  );
}

export function ActionFields({ hook, change }: FieldsProps) {
  const setArg = (index: number, value: string) =>
    change({ ...hook, command: hook.command.with(index, value) });
  return (
    <div className="grid gap-3">
      <div className="grid gap-3 @lg:grid-cols-[1fr_11rem]">
        <TextAreaField
          rows={1}
          label="Executable"
          className="font-mono"
          placeholder="/home/me/bin/notify"
          value={hook.command[0]}
          onChange={(e) => setArg(0, e.target.value)}
        />
        <TextField
          label="Timeout (seconds)"
          type="number"
          min="1"
          max="3600"
          step="1"
          value={hook.timeout}
          onChange={(e) => change({ ...hook, timeout: e.target.value })}
        />
      </div>
      {hook.command.slice(1).map((arg, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: argv positions are significant and the fields are controlled.
        <div key={i} className="grid grid-cols-[1fr_auto] items-start gap-1">
          <TextAreaField
            label={`Argument ${i + 1}`}
            rows={1}
            className="font-mono"
            value={arg}
            onChange={(e) => setArg(i + 1, e.target.value)}
          />
          <IconButton
            icon="trash"
            className="mt-6"
            label={`Remove argument ${i + 1}`}
            onClick={() => change({ ...hook, command: hook.command.filter((_, j) => j !== i + 1) })}
          />
        </div>
      ))}
      <Button
        size="sm"
        className="justify-self-start"
        icon="plus"
        onClick={() => change({ ...hook, command: [...hook.command, ""] })}
      >
        Add argument
      </Button>
      <p className="text-xs text-muted">
        The program runs as the server user in the config directory. Each argument is passed
        literally. Treat the JSON event on standard input as untrusted.
      </p>
    </div>
  );
}
