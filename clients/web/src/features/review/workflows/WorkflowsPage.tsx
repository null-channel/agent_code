import type { Project } from "@agentcode/protocol";
import { useState } from "react";
import { Button, Dialog, Icon, IconButton, SelectField, useServerView } from "../../../common";
import { activateAttrs } from "../../../common/hooks/keys";
import type { ConnectionInfo, SettingsPageProps } from "../../../extensions/types";
import { SettingRow, useSettingRows } from "../settings/rows";
import { connectionKey, errorText, useLoad } from "../shared/load";
import { LoadState } from "../shared/ui";
import { installKind } from "./build";
import { DeploymentEditor } from "./DeploymentEditor";
import {
  commands,
  commandText,
  deploymentHook,
  deploymentSteps,
  finishHook,
  finishLabel,
  type Hook,
  manual,
  newHook,
  type Rule,
  readWorkflows,
  rules,
  title,
  triggerText,
  type Workflows,
} from "./model";
import { WorkflowEditor } from "./WorkflowEditor";

export function Pipeline({ hook }: { hook: Hook }) {
  const steps = commands(hook);
  const testCopy = installKind(hook) === "test";
  return (
    <div className="flex flex-wrap items-center gap-1.5 text-xs">
      <span className="inline-flex items-center gap-1 rounded bg-accent/10 px-2 py-1 font-medium text-accent">
        <Icon name={manual(hook) ? "execute" : "refresh"} size={13} />
        {triggerText(hook)}
      </span>
      {hook.deployment &&
        deploymentSteps(hook.deployment).map((step) => (
          <code className="rounded bg-raised px-2 py-1 break-all" key={step}>
            {step}
          </code>
        ))}
      {steps.map((args, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: read-only step positions, commands can repeat.
        <span className="inline-flex min-w-0 items-center gap-1" key={`step-${i + 1}`}>
          <Icon name="chevronRight" className="shrink-0 text-muted" size={14} />
          {testCopy && i === 2 ? (
            <details className="min-w-0">
              <summary className="cursor-pointer text-accent">Install isolated test copy</summary>
              <pre className="mt-2 max-h-52 overflow-auto rounded bg-raised p-2 whitespace-pre-wrap break-all">
                {args[2]}
              </pre>
            </details>
          ) : (
            <code className="rounded bg-raised px-2 py-1 break-all">{commandText(args)}</code>
          )}
        </span>
      ))}
      {hook.commit_push_archive && (
        <>
          <Icon name="chevronRight" size={14} />
          Commit changes
          <Icon name="chevronRight" size={14} />
          Push branch
        </>
      )}
      {(hook.archive || hook.commit_push_archive) && (
        <>
          <Icon name="chevronRight" size={14} />
          <span className="inline-flex items-center gap-1">
            <Icon name="archive" size={14} />
            Archive session
          </span>
        </>
      )}
    </div>
  );
}

type Edit = { index: number; hook: Hook };

export function WorkflowsPage({ connection }: SettingsPageProps) {
  const [generation, setGeneration] = useState(0);
  if (!connection) return null;
  // Drop the previous list during a refresh. Its positions belong to the old revision.
  return (
    <Page
      key={`${connectionKey(connection)}|${generation}`}
      connection={connection}
      refresh={() => setGeneration((g) => g + 1)}
    />
  );
}

function Page({ connection, refresh }: { connection: ConnectionInfo; refresh: () => void }) {
  useSettingRows();
  const projects = useServerView().projects.filter((p) => p.machine_id === undefined);
  const [data, , setData] = useLoad(connectionKey(connection), () =>
    readWorkflows(connection.client),
  );
  const [edit, setEdit] = useState<Edit | null>(null);
  const [remove, setRemove] = useState<Edit | null>(null);
  const [rule, setRule] = useState<Rule | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const close = () => {
    setEdit(null);
    setRemove(null);
    setRule(null);
    setError(null);
  };
  if (data.state !== "ok")
    return (
      <div className="flex flex-col gap-2">
        <LoadState loaded={data} what="workflows" />
        {data.state === "error" && (
          <p className="text-xs text-muted">
            Check that this server supports workflow editing.{" "}
            <Button size="sm" onClick={refresh}>
              Retry
            </Button>
          </p>
        )}
      </div>
    );
  const { revision, workflows, runs } = data.value;
  const { hooks, archive_after_push } = workflows;
  const save = async (next: Workflows) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      setData(await readWorkflows(connection.client, { revision, workflows: next }));
      close();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const update = (index: number, hook: Hook) => {
    const next = hooks.slice();
    next[index] = hook;
    void save({ ...workflows, hooks: next });
  };
  const add = (hook: Hook) => {
    setError(null);
    setEdit({ index: hooks.length, hook });
  };
  return (
    <div className="flex max-w-4xl flex-col gap-5 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <p className="mr-auto text-muted">
          Runs on <strong className="font-medium text-fg">{connection.server.server.name}</strong>,
          even while this window is closed.
        </p>
        <SettingRow inline id="refresh-workflows">
          <IconButton
            {...activateAttrs}
            size="sm"
            icon="refresh"
            label="Refresh workflows"
            disabled={busy}
            onClick={refresh}
          />
        </SettingRow>
        <SettingRow inline id="add-workflow">
          <Button
            {...activateAttrs}
            icon="plus"
            variant="primary"
            disabled={busy}
            onClick={() => add(newHook())}
          >
            New workflow
          </Button>
        </SettingRow>
      </div>
      {!edit && !remove && !rule && error && (
        <p role="alert" className="text-danger">
          {error}
        </p>
      )}
      <div className="flex flex-col gap-3">
        <h3 className="font-semibold">After a push</h3>
        <div className="flex flex-wrap items-center gap-3 rounded-lg border border-line p-4">
          <div className="mr-auto flex flex-col gap-2">
            <div className="flex flex-wrap items-center gap-2 font-medium">
              <Icon name="send" className="text-accent" />
              <span>{archive_after_push === "never" ? "Push" : rules[archive_after_push]}</span>
              <Icon name="chevronRight" className="text-muted" />
              <Icon name="archive" />
              {archive_after_push === "never" ? "Keep session open" : "Archive session"}
            </div>
            <p className="text-xs text-muted">
              {archive_after_push === "commit_and_push"
                ? "Wait for the new commit or pull request to reach main."
                : archive_after_push === "never"
                  ? "Pushes leave the archive setting unchanged."
                  : "Wait for the pushed commits to reach main."}
            </p>
          </div>
          <SettingRow inline id="archive-after-push">
            <Button
              {...activateAttrs}
              icon="edit"
              size="sm"
              disabled={busy}
              onClick={() => {
                setError(null);
                setRule(archive_after_push);
              }}
            >
              Edit push rule
            </Button>
          </SettingRow>
        </div>
      </div>
      <div className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <h3 className="mr-auto font-semibold">Custom workflows</h3>
          {data.value.supports_deployments === false && (
            <span className="text-xs text-muted">
              Deploy requires a Linux server with Landlock ABI 9 or newer.
            </span>
          )}
          {data.value.supports_deployments && (
            <SettingRow inline id="deploy-preset">
              <Button
                {...activateAttrs}
                icon="plus"
                size="sm"
                disabled={busy}
                onClick={() => add(deploymentHook())}
              >
                Deploy
              </Button>
            </SettingRow>
          )}
          {data.value.supports_commit_push_archive && (
            <SettingRow inline id="finish-preset">
              <Button
                {...activateAttrs}
                icon="plus"
                size="sm"
                disabled={busy}
                onClick={() => add(finishHook())}
              >
                {finishLabel}
              </Button>
            </SettingRow>
          )}
          <SettingRow inline id="test-preset">
            <Button
              {...activateAttrs}
              icon="plus"
              size="sm"
              disabled={busy}
              onClick={() => add(newHook(true))}
            >
              Run tests after a turn
            </Button>
          </SettingRow>
        </div>
        {hooks.length === 0 && (
          <div className="rounded-lg border border-dashed border-line p-5">
            <p className="font-medium">Connect an event to an action</p>
            <p className="mt-1 text-muted">
              Run tests after the agent finishes, or add a button to Changes for a workflow you
              start yourself.
            </p>
          </div>
        )}
        {hooks.map((hook, index) => (
          <WorkflowCard
            // biome-ignore lint/suspicious/noArrayIndexKey: the server identifies hooks by position within the revision.
            key={`workflow-${index + 1}`}
            hook={hook}
            index={index}
            projects={projects}
            status={runs[index]?.status ?? null}
            busy={busy}
            edit={() => {
              setError(null);
              setEdit({ hook, index });
            }}
            remove={() => {
              setError(null);
              setRemove({ hook, index });
            }}
            toggle={() => update(index, { ...hook, disabled: !hook.disabled })}
            promote={
              manual(hook) &&
              !hook.disabled &&
              hooks
                .slice(0, index)
                .some(
                  (other) =>
                    manual(other) &&
                    !other.disabled &&
                    (!other.project_id || !hook.project_id || other.project_id === hook.project_id),
                )
                ? () =>
                    void save({ ...workflows, hooks: [hook, ...hooks.filter((h) => h !== hook)] })
                : null
            }
          />
        ))}
      </div>
      <p className="text-xs text-muted">
        Saving rewrites the workflows table in config.toml, including its comments. Editing or
        disabling a workflow stops its active commands. Refresh to see the latest run.
      </p>
      {edit?.hook.deployment && (
        <DeploymentEditor
          initial={edit.hook}
          projects={projects}
          busy={busy}
          error={error}
          close={close}
          connection={connection}
          onSave={(hook) => update(edit.index, hook)}
        />
      )}
      {edit && !edit.hook.deployment && (
        <WorkflowEditor
          initial={edit.hook}
          projects={projects}
          creating={edit.index === hooks.length}
          busy={busy}
          error={error}
          close={() => {
            if (!busy) close();
          }}
          onSave={(hook) => update(edit.index, hook)}
        />
      )}
      {rule && (
        <Dialog
          open
          title="Edit push rule"
          onClose={() => {
            if (!busy) close();
          }}
          footer={
            <>
              <Button disabled={busy} onClick={close}>
                Cancel
              </Button>
              <Button
                variant="primary"
                disabled={busy}
                onClick={() => void save({ ...workflows, archive_after_push: rule })}
              >
                Save rule
              </Button>
            </>
          }
        >
          <SelectField
            label="Archive session after"
            value={rule}
            onChange={(e) => setRule(e.target.value as Rule)}
            hint="Branch pushes and open pull requests stay visible until a fetch confirms the commit reached origin/main."
          >
            {Object.entries(rules).map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </SelectField>
          {error && (
            <p role="alert" className="text-danger">
              {error}
            </p>
          )}
        </Dialog>
      )}
      {remove && (
        <Dialog
          open
          title="Delete workflow?"
          onClose={() => {
            if (!busy) close();
          }}
          footer={
            <>
              <Button data-autofocus disabled={busy} onClick={close}>
                Cancel
              </Button>
              <Button
                variant="danger"
                disabled={busy}
                onClick={() =>
                  void save({ ...workflows, hooks: hooks.filter((h) => h !== remove.hook) })
                }
              >
                Delete workflow
              </Button>
            </>
          }
        >
          <p>Remove “{title(remove.hook)}” from this server and stop any active commands?</p>
          {error && (
            <p role="alert" className="text-danger">
              {error}
            </p>
          )}
        </Dialog>
      )}
    </div>
  );
}

function WorkflowCard({
  hook,
  index,
  projects,
  status,
  busy,
  edit,
  remove,
  toggle,
  promote,
}: {
  hook: Hook;
  index: number;
  projects: readonly Project[];
  status: string | null;
  busy: boolean;
  edit: () => void;
  remove: () => void;
  toggle: () => void;
  promote: (() => void) | null;
}) {
  const project = projects.find((p) => p.id === hook.project_id);
  const name = title(hook);
  return (
    <article className="flex flex-col gap-3 rounded-lg border border-line p-4">
      <div className="flex flex-wrap items-center gap-2">
        <h4 className="mr-auto font-medium break-all">{name}</h4>
        {promote && (
          <SettingRow inline id={`primary-${index}`}>
            <Button {...activateAttrs} size="sm" disabled={busy} onClick={promote}>
              Make primary
            </Button>
          </SettingRow>
        )}
        <SettingRow inline id={`toggle-${index}`}>
          <label className="flex items-center gap-1.5 text-xs">
            <input
              {...activateAttrs}
              aria-label={`Enable ${name}`}
              type="checkbox"
              checked={!hook.disabled}
              disabled={busy}
              onChange={toggle}
            />
            {hook.disabled ? "Disabled" : "Enabled"}
          </label>
        </SettingRow>
        <SettingRow inline id={`edit-${index}`}>
          <Button {...activateAttrs} size="sm" icon="edit" disabled={busy} onClick={edit}>
            Edit
          </Button>
        </SettingRow>
        <SettingRow inline id={`remove-${index}`}>
          <IconButton
            {...activateAttrs}
            size="sm"
            label={`Delete ${name}`}
            icon="trash"
            disabled={busy}
            onClick={remove}
          />
        </SettingRow>
      </div>
      <Pipeline hook={hook} />
      {Object.entries(hook.when).length > 0 && (
        <p className="font-mono text-xs break-all text-muted">
          {Object.entries(hook.when)
            .map(([k, v]) => `${k} = ${JSON.stringify(v)}`)
            .join("  ·  ")}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2 border-t border-line pt-2 text-xs text-muted">
        <Icon name="folder" size={14} />
        {project?.name ?? hook.project_id ?? "All projects"}
        {(hook.workspace || hook.deployment) && !project?.trusted && (
          <span className="text-danger">Needs project trust</span>
        )}
        {hook.command.length > 0 && (
          <>
            · {hook.workspace ? "Session workspace" : "Config directory"} · {hook.timeout_secs}s per
            step
          </>
        )}
        <span className={`ml-auto ${status?.startsWith("Failed") ? "text-danger" : ""}`}>
          {status ?? "No runs yet"}
        </span>
      </div>
    </article>
  );
}
