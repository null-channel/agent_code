import { useState } from "react";
import {
  Button,
  buttonClass,
  Icon,
  IconButton,
  Link,
  Menu,
  useConnectionInfo,
  useTrust,
} from "../../../common";
import type { SessionFeatureProps } from "../../../extensions/types";
import { usePush, usePushCapable } from "../push/use-push";
import { connectionKey, errorText } from "../shared/load";
import { LoadState } from "../shared/ui";
import { installKind, sessionButton, type Template, templates } from "./build";
import { useManualWorkflows } from "./manual";
import { type Hook, readWorkflows } from "./model";
import { WorkflowEditor } from "./WorkflowEditor";
import { Pipeline } from "./WorkflowsPage";

export function SessionWorkflows(props: SessionFeatureProps) {
  const connection = useConnectionInfo();
  return <SessionPage key={`${connectionKey(connection)}|${props.session.id}`} {...props} />;
}

function SessionPage(props: SessionFeatureProps) {
  const { session, client, view } = props;
  const capable = usePushCapable(props);
  const { status, state } = usePush(props, capable);
  const { data, items, feedback, project, loaded, reload } = useManualWorkflows(
    props,
    state.busy !== null,
    status,
    true,
  );
  const { openTrust } = useTrust();
  const [draft, setDraft] = useState<{ hook: Hook; revision: string } | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!project) return <p className="p-5 text-sm text-muted">Waiting for project details…</p>;
  if (project.machine_id !== undefined)
    return (
      <p className="p-5 text-sm text-muted">
        Connect directly to this project's server to run its workflows.
      </p>
    );

  const save = async (hook: Hook) => {
    if (!data || !draft || saving) return;
    setSaving(true);
    try {
      await readWorkflows(client, {
        revision: draft.revision,
        workflows: { ...data.workflows, hooks: [...data.workflows.hooks, hook] },
      });
      setDraft(null);
      reload();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  const branch =
    status?.branch ?? (session.workspace.mode === "worktree" ? session.workspace.branch : null);
  return (
    <div className="mx-auto flex max-w-4xl flex-col gap-5 p-4 text-sm md:p-6">
      <header className="flex flex-wrap items-center gap-2">
        <h2 className="mr-auto text-lg font-semibold">Session workflows</h2>
        <IconButton label="Refresh workflows" icon="refresh" size="sm" onClick={reload} />
        <Link to="/settings/workflows" className={buttonClass("secondary", "sm")}>
          Manage workflows
        </Link>
        {data && (
          <Menu
            align="end"
            ariaLabel="Add workflow"
            triggerClassName={buttonClass("primary", "sm")}
            label={
              <>
                <Icon name="plus" size={14} />
                Add workflow
              </>
            }
            items={(Object.keys(templates) as Template[]).map((kind) => ({
              id: kind,
              label: templates[kind],
              onSelect: () => {
                setError(null);
                setDraft({ hook: sessionButton(kind, project.id), revision: data.revision });
              },
            }))}
          />
        )}
      </header>
      <div className="flex flex-col gap-1">
        <div className="flex flex-wrap items-center gap-2">
          <Icon name="folder" size={16} />
          <span className="font-medium">{project.name}</span>
          {branch && (
            <code className="rounded bg-raised px-2 py-1 text-xs break-all">{branch}</code>
          )}
        </div>
        <code className="text-xs break-all text-muted">{session.workspace.path}</code>
        <p className="mt-1 text-muted">
          Runs on the server without starting an AI turn. Workspace commands include uncommitted
          changes.
        </p>
      </div>
      <LoadState loaded={loaded} what="workflows" />
      {data && !project.trusted && (
        <div className="flex flex-wrap items-center gap-2 rounded-lg border border-line p-3">
          <span className="mr-auto">Trust this project to run workspace commands.</span>
          <Button size="sm" icon="shield" onClick={() => openTrust(project.id)}>
            Review project trust
          </Button>
        </div>
      )}
      {data && items.length === 0 && (
        <p className="rounded-lg border border-dashed border-line p-5 text-muted">
          No session buttons available. Add a workflow for {project.name} to run it from any of its
          sessions.
        </p>
      )}
      {(view.runningTurn !== null || session.status === "waiting") && (
        <p className="text-warn">Wait for this turn to finish before running a workflow.</p>
      )}
      {feedback}
      {items.map(({ id, label, hook, progress, onSelect, disabled }) => {
        const kind = installKind(hook);
        const blocked = (hook.workspace || !!hook.deployment) && !project.trusted;
        return (
          <article
            key={id}
            className="flex min-w-0 flex-col gap-3 rounded-lg border border-line p-4"
          >
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="mr-auto font-semibold break-all">{label}</h3>
              {progress && (
                <span
                  role="status"
                  className={
                    progress.startsWith("Failed")
                      ? "text-danger"
                      : progress === "Succeeded"
                        ? "text-ok"
                        : "text-muted"
                  }
                >
                  {progress}
                </span>
              )}
              <Button
                size="sm"
                icon="execute"
                aria-label={`Run ${label}`}
                disabled={blocked || disabled}
                onClick={onSelect}
              >
                Run
              </Button>
            </div>
            {kind === "local" && (
              <p className="text-muted">
                Replaces your desktop app and CLI. Reopen the app after installation.
              </p>
            )}
            {kind === "test" && (
              <p className="text-muted">
                Creates a separate launcher named{" "}
                <strong>Agentcode Test · {session.id.slice(-8)}</strong> with its own server and
                chats.
              </p>
            )}
            <Pipeline hook={hook} />
            <p className="text-xs text-muted">
              {hook.workspace
                ? "Session workspace"
                : hook.commit_push_archive
                  ? "Session Git repository"
                  : "Server config directory"}{" "}
              · {hook.timeout_secs}s per step
            </p>
          </article>
        );
      })}
      {draft && (
        <WorkflowEditor
          initial={draft.hook}
          creating
          sessionOnly
          projects={[project]}
          busy={saving}
          error={error}
          close={() => setDraft(null)}
          onSave={(hook) => void save(hook)}
        />
      )}
    </div>
  );
}
