import type { Project } from "@agentcode/protocol";
import { type ReactNode, useId, useState } from "react";
import { Button, Dialog, IconButton, SelectField, TextAreaField, TextField } from "../../../common";
import {
  commands,
  finishLabel,
  type Hook,
  labels,
  presets,
  type Scalar,
  success,
  trigger,
} from "./model";

let nextId = 0;
const arg = (value: string) => ({ id: ++nextId, value });
const step = (args: string[]) => ({ id: ++nextId, args: args.map(arg) });
const filter = (path: string, value: Scalar) => ({
  id: ++nextId,
  path,
  value: String(value),
  kind: typeof value,
});

function Stage({
  number,
  label,
  children,
}: {
  number: number;
  label: string;
  children: ReactNode;
}) {
  return (
    <section className="relative border-l border-line pb-6 pl-5 last:border-transparent last:pb-0">
      <div className="absolute -left-3 top-0 flex size-6 items-center justify-center rounded-full bg-accent text-xs font-semibold text-accent-fg">
        {number}
      </div>
      <h3 className="mb-3 pt-0.5 text-sm font-semibold">{label}</h3>
      <div className="flex flex-col gap-3">{children}</div>
    </section>
  );
}

export function WorkflowEditor({
  initial,
  sessionOnly = false,
  projects,
  creating,
  busy,
  error,
  onSave,
  close,
}: {
  initial: Hook;
  sessionOnly?: boolean;
  projects: readonly Project[];
  creating: boolean;
  busy: boolean;
  error: string | null;
  onSave: (hook: Hook) => void;
  close: () => void;
}) {
  const form = useId();
  const [name, setName] = useState(initial.name);
  const [event, setEvent] = useState(trigger(initial));
  const [multiple, setMultiple] = useState(initial.on.filter((v) => v !== "manual"));
  const [conditions, setConditions] = useState(() =>
    Object.entries(initial.when)
      .filter(
        ([key]) =>
          !(event === "success" && key === success) &&
          !(event === "pushed" && key === "/data/pushed"),
      )
      .map(([key, value]) => filter(key, value)),
  );
  const [project, setProject] = useState(initial.project_id ?? "");
  const [workspace, setWorkspace] = useState(initial.workspace);
  const [archive, setArchive] = useState(initial.archive);
  const [seconds, setSeconds] = useState(String(initial.timeout_secs));
  const [steps, setSteps] = useState(() => commands(initial).map(step));
  const [problem, setProblem] = useState<string | null>(null);
  const finish = initial.commit_push_archive === true;
  const canArchive = event === "manual" || event === "success";
  const selected = projects.find((p) => p.id === project);
  const replace = (s: ReturnType<typeof step>, args: ReturnType<typeof arg>[]) => {
    setSteps(steps.map((other) => (other === s ? { ...s, args } : other)));
  };
  const save = () => {
    const on =
      event === "custom"
        ? multiple
        : [
            event === "success"
              ? "turn.completed"
              : event === "pushed"
                ? "workspace.pushed"
                : event,
          ];
    if (!on.length) return setProblem("Select at least one event.");
    const when: Record<string, Scalar> = {};
    if (event === "success") when[success] = "completed";
    if (event === "pushed") when["/data/pushed"] = true;
    if (event !== "manual")
      for (const f of conditions) {
        if (!f.path.startsWith("/") || Object.hasOwn(when, f.path))
          return setProblem("Use a unique field path starting with / for each condition.");
        if (f.kind === "number" && (!f.value.trim() || !Number.isFinite(Number(f.value))))
          return setProblem("Enter a valid number for the condition.");
        when[f.path] =
          f.kind === "number"
            ? Number(f.value)
            : f.kind === "boolean"
              ? f.value === "true"
              : f.value;
      }
    const [command = [], ...next_commands] = steps.map((s) => s.args.map((a) => a.value));
    if (!finish && !steps.length && !(canArchive && archive))
      return setProblem("Add a command or choose Archive session.");
    if (steps.some((s) => !s.args[0]?.value.startsWith("/")))
      return setProblem("Each executable needs an absolute path, such as /usr/bin/env.");
    if (workspace && steps.length && !project)
      return setProblem("Choose a project for workspace commands.");
    setProblem(null);
    onSave({
      name,
      disabled: initial.disabled,
      on,
      when,
      command,
      next_commands,
      timeout_secs: Number(seconds),
      ...(project ? { project_id: project } : {}),
      workspace: workspace && steps.length > 0,
      archive: canArchive && archive,
      ...(finish ? { commit_push_archive: true } : {}),
    });
  };
  return (
    <Dialog
      open
      wide
      title={creating ? "New workflow" : "Edit workflow"}
      onClose={close}
      footer={
        <>
          <Button onClick={close} disabled={busy}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form={form} disabled={busy}>
            {busy ? "Saving…" : "Save workflow"}
          </Button>
        </>
      }
    >
      <form
        id={form}
        className="text-sm"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <fieldset disabled={busy} className="min-w-0">
          <TextField
            label="Workflow name"
            placeholder={finish ? finishLabel : "Run project tests"}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <div className="mt-5 ml-3">
            <Stage number={1} label="When">
              <div className="grid gap-3 sm:grid-cols-2">
                <SelectField
                  label="Trigger"
                  disabled={finish || sessionOnly}
                  value={event}
                  onChange={(e) => setEvent(e.target.value)}
                >
                  {Array.from(labels, ([value, label]) => (
                    <option key={value} value={value}>
                      {label}
                    </option>
                  ))}
                  <option value="custom">Multiple events…</option>
                </SelectField>
                <SelectField
                  label="Project"
                  disabled={sessionOnly}
                  value={project}
                  onChange={(e) => setProject(e.target.value)}
                >
                  <option value="">All projects on this server</option>
                  {project && !selected && <option value={project}>{project} (unavailable)</option>}
                  {projects.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name} · {p.root}
                    </option>
                  ))}
                </SelectField>
              </div>
              {event === "custom" && (
                <div className="grid gap-1 text-xs sm:grid-cols-2">
                  {Array.from(labels.keys())
                    .filter((k) => k.includes(".") || k === "*")
                    .map((key) => (
                      <label key={key} className="flex gap-2">
                        <input
                          type="checkbox"
                          checked={multiple.includes(key)}
                          onChange={(e) =>
                            setMultiple(
                              e.target.checked
                                ? [...multiple, key]
                                : multiple.filter((v) => v !== key),
                            )
                          }
                        />
                        {key}
                      </label>
                    ))}
                </div>
              )}
              {event === "manual" ? (
                <p className="text-xs text-muted">
                  Run this button from the Workflows tab of a session. The first matching button
                  also appears in Changes.
                </p>
              ) : (
                <>
                  {conditions.map((f) => {
                    const update = (patch: Partial<typeof f>) =>
                      setConditions(conditions.map((c) => (c === f ? { ...c, ...patch } : c)));
                    return (
                      <div key={f.id} className="flex flex-wrap items-end gap-2">
                        <div className="min-w-32 flex-1">
                          <TextField
                            label="Event field"
                            placeholder="/data/branch"
                            value={f.path}
                            onChange={(e) => update({ path: e.target.value })}
                          />
                        </div>
                        <SelectField
                          label="Type"
                          value={f.kind}
                          onChange={(e) =>
                            update({
                              kind: e.target.value as typeof f.kind,
                              value: e.target.value === "boolean" ? "true" : "",
                            })
                          }
                        >
                          <option value="string">Text</option>
                          <option value="boolean">Boolean</option>
                          <option value="number">Number</option>
                        </SelectField>
                        <div className="min-w-24 flex-1">
                          {f.kind === "boolean" ? (
                            <SelectField
                              label="Equals"
                              value={f.value}
                              onChange={(e) => update({ value: e.target.value })}
                            >
                              <option>true</option>
                              <option>false</option>
                            </SelectField>
                          ) : (
                            <TextField
                              label="Equals"
                              value={f.value}
                              onChange={(e) => update({ value: e.target.value })}
                            />
                          )}
                        </div>
                        <IconButton
                          label="Remove condition"
                          icon="close"
                          onClick={() => setConditions(conditions.filter((c) => c !== f))}
                        />
                      </div>
                    );
                  })}
                  <Button
                    className="self-start"
                    size="sm"
                    icon="plus"
                    onClick={() => setConditions([...conditions, filter("", "")])}
                  >
                    Add condition
                  </Button>
                </>
              )}
            </Stage>
            <Stage number={2} label={finish ? "Commit and push" : "Run in order"}>
              {steps.length > 0 && (
                <>
                  <div className="grid gap-3 sm:grid-cols-2">
                    <SelectField
                      label="Working directory"
                      disabled={sessionOnly}
                      value={workspace ? "workspace" : "config"}
                      onChange={(e) => setWorkspace(e.target.value === "workspace")}
                    >
                      <option value="config">Server config directory</option>
                      <option value="workspace">Session workspace</option>
                    </SelectField>
                    <TextField
                      label="Timeout per step (seconds)"
                      type="number"
                      required
                      min={1}
                      max={3600}
                      value={seconds}
                      onChange={(e) => setSeconds(e.target.value)}
                    />
                  </div>
                  {workspace && selected?.trusted && (
                    <p className="text-xs text-muted">
                      Workspace commands may execute code the agent just wrote.
                    </p>
                  )}
                  {workspace && !selected?.trusted && (
                    <p className="text-xs text-muted">
                      Workspace commands need a specific trusted project. Trust it in project
                      settings before running.
                    </p>
                  )}
                </>
              )}
              {steps.map((s, index) => {
                const move = (delta: number) => {
                  const reordered = steps.filter((other) => other !== s);
                  reordered.splice(index + delta, 0, s);
                  setSteps(reordered);
                };
                return (
                  <fieldset
                    key={s.id}
                    className="flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-surface p-3"
                  >
                    <div className="flex flex-wrap items-center gap-1">
                      <span className="mr-auto font-medium">Command {index + 1}</span>
                      {steps.length > 1 && (
                        <>
                          <Button
                            size="sm"
                            variant="ghost"
                            disabled={index === 0}
                            onClick={() => move(-1)}
                          >
                            Move up
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            disabled={index === steps.length - 1}
                            onClick={() => move(1)}
                          >
                            Move down
                          </Button>
                        </>
                      )}
                      <IconButton
                        label={`Remove command ${index + 1}`}
                        icon="trash"
                        size="sm"
                        onClick={() => setSteps(steps.filter((other) => other !== s))}
                      />
                    </div>
                    <div className="flex flex-wrap items-center gap-1">
                      <span className="mr-1 text-xs text-muted">Command presets</span>
                      {presets.map((p) => (
                        <Button
                          key={p.join(" ")}
                          size="sm"
                          className="font-mono"
                          onClick={() => {
                            replace(s, ["/usr/bin/env", ...p].map(arg));
                            setWorkspace(true);
                            if (seconds === "30") setSeconds("600");
                          }}
                        >
                          {p.join(" ")}
                        </Button>
                      ))}
                    </div>
                    {s.args.map((a, i) => (
                      <div key={a.id} className="flex items-end gap-2">
                        <div className="min-w-0 flex-1">
                          <TextAreaField
                            rows={a.value.includes("\n") ? 3 : 1}
                            className="font-mono"
                            label={i === 0 ? "Executable" : `Argument ${i}`}
                            placeholder={i === 0 ? "/absolute/path/to/program" : ""}
                            value={a.value}
                            onChange={(e) =>
                              replace(
                                s,
                                s.args.map((item) =>
                                  item === a ? { ...item, value: e.target.value } : item,
                                ),
                              )
                            }
                          />
                        </div>
                        {i > 0 && (
                          <IconButton
                            label={`Remove argument ${i}`}
                            icon="close"
                            onClick={() =>
                              replace(
                                s,
                                s.args.filter((item) => item !== a),
                              )
                            }
                          />
                        )}
                      </div>
                    ))}
                    <Button
                      variant="ghost"
                      size="sm"
                      className="self-start"
                      icon="plus"
                      onClick={() => replace(s, [...s.args, arg("")])}
                    >
                      Add argument
                    </Button>
                  </fieldset>
                );
              })}
              {finish ? (
                <p>
                  Review all changed files and edit the commit message before pushing the branch to
                  origin.
                </p>
              ) : (
                <>
                  <Button
                    size="sm"
                    className="self-start"
                    icon="plus"
                    onClick={() => setSteps([...steps, step([""])])}
                  >
                    Add command
                  </Button>
                  <p className="text-xs text-muted">
                    Commands run as the server user. Each argument is passed literally. A failed
                    step stops the workflow.
                  </p>
                </>
              )}
            </Stage>
            {finish && (
              <Stage number={3} label="Archive session">
                <p>
                  Archive only after the new commit reaches main. Failed pushes and empty commits
                  leave the session open.
                </p>
              </Stage>
            )}
            {canArchive && !finish && (
              <Stage number={3} label="On success">
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={archive}
                    onChange={(e) => setArchive(e.target.checked)}
                  />
                  Archive session
                </label>
                {event === "success" && (
                  <p>
                    Only applies outside Git repositories. Git sessions wait for a push or merge to
                    main.
                  </p>
                )}
              </Stage>
            )}
          </div>
        </fieldset>
        {(problem || error) && (
          <p className="sticky bottom-0 mt-4 bg-surface p-2 text-danger" role="alert">
            {problem || error}
          </p>
        )}
      </form>
    </Dialog>
  );
}
