import type { WorkspacePushResult, WorkspaceStatusResult } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import {
  Button,
  Dialog,
  type MenuItem,
  useConnectionInfo,
  useServerView,
  useTrust,
} from "../../../common";
import { useTrackWorkflow } from "../../../common/WorkflowActivity";
import type { SessionFeatureProps } from "../../../extensions/types";
import { PushDialog } from "../push/PushDialog";
import { connectionKey, errorText, useLoad } from "../shared/load";
import { installKind } from "./build";
import { type Hook, manual, readWorkflows, supportsWorkflows, title } from "./model";
import { Pipeline } from "./WorkflowsPage";

// A session on a relayed machine has its own config. Only offer actions when
// we can positively identify the session as belonging to the connected server.
export function useManualWorkflows(
  { session, scopes, view, call }: SessionFeatureProps,
  busy: boolean,
  status: WorkspaceStatusResult | null,
  showResults = false,
) {
  const connection = useConnectionInfo();
  const trackWorkflow = useTrackWorkflow();
  const { openTrust } = useTrust();
  const project = useServerView().projects.find((p) => p.id === session.project_id);
  const key =
    connection &&
    supportsWorkflows(connection.server.capabilities) &&
    project &&
    project.machine_id === undefined &&
    scopes.includes("admin") &&
    scopes.includes("operate")
      ? `${connectionKey(connection)}|${session.id}`
      : null;
  const [loaded, reload] = useLoad(key, async () => {
    if (!connection) return null;
    return { key, snapshot: await readWorkflows(connection.client, undefined, session.id) };
  });
  const data = loaded.state === "ok" && loaded.value?.key === key ? loaded.value?.snapshot : null;
  const [picked, setPicked] = useState<{
    key: string | null;
    index: number;
    revision: string;
  } | null>(null);
  const [sending, setSending] = useState(false);
  const [notice, setNotice] = useState<{
    key: string | null;
    message: string;
    error: boolean;
  } | null>(null);
  const scoped = data?.session_id === session.id;
  const active =
    scoped &&
    data?.runs.some((run) => run.status === "Queued" || run.status?.startsWith("Running"));
  useEffect(() => {
    if (!data || !active) return;
    const timer = window.setTimeout(reload, 1500);
    return () => window.clearTimeout(timer);
  }, [active, data, reload]);
  const disabled =
    busy || sending || active || view.runningTurn !== null || session.status === "waiting";
  const items: (MenuItem & { hook: Hook; progress: string | null })[] = [];
  if (data && connection) {
    data.workflows.hooks.forEach((hook, index) => {
      if (
        !manual(hook) ||
        hook.disabled ||
        (hook.commit_push_archive && (!status?.changed || session.archived)) ||
        (hook.project_id && hook.project_id !== session.project_id)
      )
        return;
      items.push({
        id: `workflow-${index}`,
        label: title(hook),
        icon: "execute",
        disabled,
        hook,
        progress: scoped ? (data.runs[index]?.status ?? null) : null,
        onSelect: () => setPicked({ key, index, revision: data.revision }),
      });
    });
  }
  const index = picked?.key === key && picked?.revision === data?.revision ? picked.index : -1;
  const hook = data?.workflows.hooks[index];
  const request = async (commit_message?: string) => {
    if (!connection || !data) throw new Error("Workflow unavailable.");
    return trackWorkflow(
      connection.client.callRaw("workflow/run", {
        session_id: session.id,
        revision: data.revision,
        index,
        ticket: data.runs[index]?.ticket,
        ...(hook?.deployment ? { confirm_deployment: true } : {}),
        ...(commit_message !== undefined ? { commit_message } : {}),
      }),
      commit_message !== undefined ? session.id : undefined,
    );
  };
  const finish = async (message: string) => {
    try {
      const result = (await request(message)) as WorkspacePushResult;
      if (!result?.commit || !result.pushed) throw new Error("No new commit was pushed.");
      return result;
    } finally {
      reload();
    }
  };
  const run = async () => {
    if (!connection || !hook || !data || sending) return;
    setSending(true);
    try {
      await request();
      setNotice(
        scoped && showResults
          ? null
          : {
              key,
              message: `${title(hook)} queued. View results in ${scoped ? "the Workflows tab" : "Settings → Workflows"}.`,
              error: false,
            },
      );
    } catch (e) {
      setNotice({ key, message: errorText(e), error: true });
    } finally {
      setPicked(null);
      setSending(false);
      reload();
    }
  };
  const blocked = (hook?.workspace || !!hook?.deployment) && !project?.trusted;
  const kind = hook && installKind(hook);
  return {
    items,
    data,
    reload,
    project,
    loaded,
    feedback: (
      <>
        {hook?.commit_push_archive && (
          <PushDialog
            mode={{ finish }}
            view={view}
            session={session}
            call={call}
            onClose={() => setPicked(null)}
          />
        )}
        {hook && !hook.commit_push_archive && (
          <Dialog
            open
            title={`Run ${title(hook)}?`}
            description={session.title ?? "Current session"}
            onClose={() => setPicked(null)}
            footer={
              <>
                <Button data-autofocus onClick={() => setPicked(null)}>
                  Cancel
                </Button>
                <Button variant="primary" disabled={blocked || disabled} onClick={() => void run()}>
                  Run workflow
                </Button>
              </>
            }
          >
            {kind && (
              <p className="mb-3 text-sm">
                {kind === "local"
                  ? "Replaces the desktop app and CLI on the server computer. Reopen the app after installation."
                  : `Installs Agentcode Test · ${session.id.slice(-8)} with its own server, settings and chats. Your regular installation stays in place.`}
              </p>
            )}
            <Pipeline hook={hook} />
            {blocked && (
              <Button
                className="mt-3"
                icon="shield"
                onClick={() => {
                  setPicked(null);
                  openTrust(session.project_id);
                }}
              >
                Review project trust
              </Button>
            )}
            {hook.command.length > 0 && (
              <p className="mt-3 text-xs text-muted">
                {blocked
                  ? "Trust this project before running workspace commands."
                  : hook.workspace
                    ? `Runs in ${session.workspace.path}${session.workspace.mode === "worktree" ? ` · ${session.workspace.branch}` : ""}`
                    : "Runs in the server config directory."}
              </p>
            )}
          </Dialog>
        )}
        {notice?.key === key && (
          <div className="flex basis-full items-center gap-2 text-xs">
            <p
              role={notice.error ? "alert" : "status"}
              className={notice.error ? "text-danger" : "text-muted"}
            >
              {notice.message}
            </p>
            <Button variant="ghost" size="sm" onClick={() => setNotice(null)}>
              Dismiss
            </Button>
          </div>
        )}
      </>
    ),
  };
}
