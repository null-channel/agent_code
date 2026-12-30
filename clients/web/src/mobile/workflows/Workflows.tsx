import type { Project, SessionSummary } from "@agentcode/protocol";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { describeError } from "../../features/composer/errors";
import { useLoad } from "../../features/review/shared/load";
import {
  commands,
  commandText,
  deploymentSteps,
  type Hook,
  manual,
  readWorkflows,
  type Snapshot,
  supportsWorkflows,
  title,
} from "../../features/review/workflows/model";
import { onCurrentConnection } from "../chat/connection";
import type { Active } from "../connection";
import "./workflows.css";

export interface FinishWorkflow {
  index: number;
  revision: string;
  ticket: number;
  title: string;
}

export function canRunWorkflows(active: Active, project: Project | undefined): boolean {
  return (
    project !== undefined &&
    project.machine_id === undefined &&
    active.info.scopes.includes("admin") &&
    active.info.scopes.includes("operate") &&
    supportsWorkflows(active.info.capabilities)
  );
}

type Props = {
  active: Active;
  session: SessionSummary;
  project: Project | undefined;
  onFinish: (workflow: FinishWorkflow) => void;
};

type Selection = { key: string; workflow: FinishWorkflow };

export function Workflows({ active, session, project, onFinish }: Props) {
  const allowed = canRunWorkflows(active, project) && project?.id === session.project_id;
  const connection = useSyncExternalStore(
    active.client.status.subscribe,
    active.client.status.getSnapshot,
  );
  const online = active.online && connection.state === "connected";
  const key =
    allowed && online
      ? `${active.info.server.id}/${connection.handshake.connection}/${session.id}`
      : null;
  const [loaded, reload] = useLoad(key, async () => {
    const snapshot = await readWorkflows(active.client, undefined, session.id);
    if (snapshot.session_id != null && snapshot.session_id !== session.id) {
      throw new Error("The server returned workflows for another chat.");
    }
    return { key, info: active.info, snapshot };
  });
  const latest = loaded.state === "ok" && loaded.value.key === key ? loaded.value : null;
  const snapshot = latest?.info === active.info ? latest.snapshot : null;
  const scoped = snapshot?.session_id === session.id;
  const running =
    scoped &&
    snapshot.runs.some(({ status }) => status === "Queued" || status?.startsWith("Running"));
  const [selected, setSelected] = useState<Selection | null>(null);
  const [notice, setNotice] = useState<{
    index: number;
    text: string;
    error: boolean;
  } | null>(null);
  const [pending, setPending] = useState<Snapshot | null>(null);
  const submitting = useRef(false);
  const turnBusy = session.status === "running" || session.status === "waiting";
  const locked = turnBusy || running || submitting.current || pending === snapshot;

  useEffect(() => {
    if (!running || !snapshot || !online) return;
    const timer = window.setTimeout(reload, 1500);
    return () => window.clearTimeout(timer);
  }, [running, snapshot, online, reload]);

  const run = async (workflow: FinishWorkflow) => {
    if (!online || !snapshot || locked || submitting.current) return;
    submitting.current = true;
    setPending(snapshot);
    setSelected(null);
    setNotice(null);
    const { index, revision, ticket } = workflow;
    try {
      await onCurrentConnection(active.client, (options) =>
        active.client.callRaw(
          "workflow/run",
          {
            session_id: session.id,
            index,
            revision,
            ticket,
            ...(snapshot.workflows.hooks[index]?.deployment ? { confirm_deployment: true } : {}),
          },
          options,
        ),
      );
      setNotice({ index, text: `${workflow.title} queued.`, error: false });
    } catch (error) {
      setNotice({ index, text: describeError(error), error: true });
    } finally {
      submitting.current = false;
      reload();
    }
  };

  if (!allowed) {
    return <WorkflowAccess active={active} project={project} />;
  }

  const items = snapshot?.workflows.hooks.flatMap((hook, index) =>
    manual(hook) && !hook.disabled && (!hook.project_id || hook.project_id === session.project_id)
      ? [{ hook, index, result: snapshot.runs[index] }]
      : [],
  );
  const showNotice = notice && (notice.error || !scoped || !snapshot.runs[notice.index]?.status);

  return (
    <div className="mobile-workflows">
      <div className="mobile-workflow-top">
        <span className="mobile-workflow-note">
          {project?.name}
          {session.workspace.mode === "worktree" ? ` · ${session.workspace.branch}` : ""}
        </span>
        <button type="button" disabled={!online} onClick={reload}>
          Refresh
        </button>
      </div>
      {!online ? (
        <p className="mobile-workflow-note" role="status">
          Reconnecting to the server…
        </p>
      ) : loaded.state === "error" ? (
        <p className="mobile-workflow-alert" role="alert">
          {describeError(loaded.error)}
        </p>
      ) : !snapshot ? (
        <p className="mobile-workflow-note" role="status">
          Loading workflows…
        </p>
      ) : items?.length === 0 ? (
        <p className="mobile-workflow-note">No manual workflows are configured for this project.</p>
      ) : null}
      {turnBusy && <p className="mobile-workflow-note">Wait for the turn to finish.</p>}
      {showNotice && (
        <p
          className={notice.error ? "mobile-workflow-alert" : "mobile-workflow-note"}
          role={notice.error ? "alert" : "status"}
        >
          {notice.text}
        </p>
      )}
      {snapshot &&
        items?.map(({ hook, index, result }) => {
          const label = title(hook);
          const status = scoped ? result?.status : null;
          const blocked = (hook.workspace || !!hook.deployment) && !project?.trusted;
          const finish = hook.commit_push_archive === true;
          const finishUnavailable =
            finish && (session.archived || !active.info.capabilities.workspace.push);
          const workflow =
            result && Number.isSafeInteger(result.ticket)
              ? { index, revision: snapshot.revision, ticket: result.ticket, title: label }
              : null;
          const showingConfirmation =
            selected?.key === key &&
            selected.workflow.index === index &&
            selected.workflow.revision === workflow?.revision &&
            selected.workflow.ticket === workflow.ticket;
          const disabled = !online || locked || blocked || finishUnavailable || !workflow;
          return (
            <article className="mobile-workflow" key={`${snapshot.revision}/${index}`}>
              <div className="mobile-workflow-top">
                <h3 dir="auto">{label}</h3>
                {!showingConfirmation && (
                  <button
                    type="button"
                    aria-label={`${finish ? "Review" : "Run"} ${label}`}
                    disabled={disabled}
                    onClick={() => {
                      if (!workflow || disabled || key === null) return;
                      if (finish) onFinish(workflow);
                      else setSelected({ key, workflow });
                    }}
                  >
                    {finish ? "Review" : "Run"}
                  </button>
                )}
              </div>
              {status && (
                <p
                  className={
                    status.startsWith("Failed") ? "mobile-workflow-alert" : "mobile-workflow-note"
                  }
                  role="status"
                >
                  {status}
                </p>
              )}
              {!showingConfirmation && (
                <p className="mobile-workflow-note">
                  {blocked
                    ? "Trust this project on the server to run this workflow."
                    : finishUnavailable
                      ? session.archived
                        ? "This chat is archived."
                        : "This server cannot push changes."
                      : finish
                        ? "Commit changes, push, then archive this chat."
                        : hook.deployment
                          ? "Review deployment targets before running."
                          : hook.workspace
                            ? "Session workspace"
                            : hook.command.length > 0
                              ? "Server configuration directory"
                              : "Archive this chat"}
                </p>
              )}
              {showingConfirmation && workflow && (
                <section className="mobile-workflow-confirm" aria-label={`Confirm ${label}`}>
                  <h4 dir="auto">Run {label}?</h4>
                  <WorkflowSteps hook={hook} session={session} />
                  <div className="mobile-workflow-actions">
                    <button type="button" onClick={() => setSelected(null)}>
                      Cancel
                    </button>
                    <button
                      type="button"
                      data-primary
                      disabled={disabled}
                      onClick={() => void run(workflow)}
                    >
                      Run workflow
                    </button>
                  </div>
                </section>
              )}
            </article>
          );
        })}
    </div>
  );
}

function WorkflowAccess({ active, project }: { active: Active; project: Project | undefined }) {
  if (!project) return <p className="mobile-workflow-note">Waiting for project details…</p>;
  if (project.machine_id !== undefined) {
    return (
      <p className="mobile-workflow-note">
        Connect directly to this project's server to run its workflows.
      </p>
    );
  }
  if (!supportsWorkflows(active.info.capabilities)) {
    return <p className="mobile-workflow-note">This server version does not support workflows.</p>;
  }
  return (
    <p className="mobile-workflow-note">
      To run workflows, disconnect and pair again. When creating a new code in Settings → Access,
      select Read, Operate and Admin. Admin also allows managing tokens and server settings.
    </p>
  );
}

function WorkflowSteps({ hook, session }: { hook: Hook; session: SessionSummary }) {
  const steps = commands(hook);
  return (
    <>
      {hook.deployment && deploymentSteps(hook.deployment).map((step) => <p key={step}>{step}</p>)}
      {steps.length > 0 && (
        <>
          <p className="mobile-workflow-note">
            {hook.workspace
              ? `Runs in ${session.workspace.path}.`
              : "Runs in the server configuration directory."}
          </p>
          <ol>
            {steps.map((args, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: steps are ordered and can repeat.
              <li key={index}>
                <code dir="ltr">{commandText(args)}</code>
              </li>
            ))}
          </ol>
        </>
      )}
      {hook.archive && <p>Archives this chat after the workflow succeeds.</p>}
    </>
  );
}
