import { isRpcError, machineById, type ServerView } from "@agentcode/client";
import type {
  SessionSummary,
  WorkspacePushResult,
  WorkspaceStatusResult,
} from "@agentcode/protocol";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { suggestCommitMessage } from "../../features/review/push/commit-message";
import { errorText, useLoad } from "../../features/review/shared/load";
import { onCurrentConnection } from "../chat/connection";
import type { Active } from "../connection";
import { SessionDiff } from "./SessionDiff";
import "./review.css";

export interface FinishWorkflow {
  readonly index: number;
  readonly revision: string;
  readonly ticket?: number;
  readonly title: string;
}

interface ReviewProps {
  readonly active: Active;
  readonly session: SessionSummary;
  readonly project: ServerView["projects"][number] | undefined;
  readonly finish?: FinishWorkflow;
  readonly onDone: () => void;
}

function count(value: number, unit: string) {
  return `${value} ${unit}${value === 1 ? "" : "s"}`;
}

// The preflight detects changes to the branch, remote or the advertised list of work.
function statusKey(status: WorkspaceStatusResult) {
  return JSON.stringify([
    status.git,
    status.branch,
    status.remote?.key,
    status.published,
    status.changed,
    status.unpushed,
    status.ahead,
    status.behind,
    status.files?.map((file) => [file.path, file.change]),
    status.commits?.map((commit) => commit.id),
  ]);
}

function pushBlocker(
  status: WorkspaceStatusResult,
  worktree: boolean,
  finish: FinishWorkflow | undefined,
) {
  if (!status.git) return "This workspace is unavailable or isn’t a Git repository.";
  if (!status.branch) return "Check out a branch on the server before pushing.";
  if (!status.remote) return "Add an origin remote on the server before pushing.";
  if (finish && status.changed === 0) return "This workflow needs a new commit.";
  if (!worktree && (status.behind ?? 0) > 0)
    return "The branch is behind origin. Update it before pushing.";
  if (status.changed > 0) return null;
  const todo =
    worktree && status.unpushed !== undefined
      ? status.unpushed > 0
      : !status.published || (status.ahead ?? 0) > 0;
  return todo ? null : "Everything is up to date with origin.";
}

export function Review({ active, session, project, finish, onDone }: ReviewProps) {
  const { client, info, server } = active;
  const view = useSyncExternalStore(server.subscribe, server.getSnapshot);
  const machine = project?.machine_id ? machineById(view, project.machine_id) : null;
  const workspace =
    machine === null ? info.capabilities.workspace : machine?.capabilities?.workspace;
  const online = active.online && view.sync === "synced";
  const reachable = machine === null || machine?.status === "connected";
  const mayRead = online && reachable && project?.git === true && info.scopes.includes("read");
  const mayReadStatus = mayRead && workspace?.push === true;
  const worktree = session.workspace.mode === "worktree";
  const [version, setVersion] = useState(0);
  const snapshot = `${session.id}/${session.updated_at}/${version}`;
  const [loaded] = useLoad(mayReadStatus ? snapshot : null, async () => ({
    snapshot,
    status: await client.call("workspace/status", { session_id: session.id, detail: true }),
  }));
  const status =
    mayReadStatus && loaded.state === "ok" && loaded.value.snapshot === snapshot
      ? loaded.value.status
      : null;

  const [message, setMessage] = useState(() => suggestCommitMessage(session.title));
  const [confirming, setConfirming] = useState<typeof status>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<WorkspacePushResult | null>(null);
  const inFlight = useRef(false);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const blocked = !online
    ? "Waiting for the server to reconnect."
    : !reachable
      ? "This session’s machine is disconnected."
      : !info.scopes.includes("operate") || (finish && !info.scopes.includes("admin"))
        ? "This connection is read only for this action."
        : session.archived || session.status === "closed"
          ? "Reopen this session before pushing."
          : session.status !== "idle" && session.status !== "error"
            ? "Wait for the current turn to finish before pushing."
            : finish && project?.machine_id
              ? "This workflow runs on the connected server’s sessions."
              : status && pushBlocker(status, worktree, finish);
  const current = useRef({ blocked, status });
  current.current = { blocked, status };
  const refresh = () => {
    setConfirming(null);
    setVersion((value) => value + 1);
  };
  const ready = status !== null && blocked === null && !busy;
  const confirmingNow = confirming !== null && confirming === status;
  const changed = status?.changed ?? 0;
  const outgoing = status?.unpushed ?? status?.ahead ?? status?.commits?.length ?? 0;
  const action = changed > 0 ? "Commit and push" : "Push";

  const submit = async () => {
    if (!ready || !confirmingNow || inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    let sent = false;
    let completed = false;
    try {
      await onCurrentConnection(client, async (options) => {
        const latest = await client.call(
          "workspace/status",
          { session_id: session.id, detail: true },
          options,
        );
        if (
          !mounted.current ||
          current.current.blocked !== null ||
          current.current.status !== status
        )
          return;
        if (statusKey(latest) !== statusKey(status)) {
          setError("Workspace status changed. Review the refreshed changes before confirming.");
          return;
        }
        sent = true;
        const outcome = finish
          ? ((await client.callRaw(
              "workflow/run",
              {
                session_id: session.id,
                revision: finish.revision,
                index: finish.index,
                ...(finish.ticket !== undefined ? { ticket: finish.ticket } : {}),
                commit_message: message.trim(),
              },
              options,
            )) as WorkspacePushResult)
          : await client.call(
              "workspace/push",
              {
                session_id: session.id,
                ...(changed > 0 && message.trim() ? { message: message.trim() } : {}),
              },
              options,
            );
        if (mounted.current) {
          if (outcome?.pushed === true && (!(finish || changed > 0) || outcome.commit)) {
            completed = true;
            setResult(outcome);
          } else {
            setError(
              outcome?.commit
                ? `Commit ${outcome.commit.slice(0, 12)} was created. The server reported no new push.`
                : "The server reported no new push. Review the refreshed status.",
            );
          }
        }
      });
    } catch (cause) {
      if (mounted.current) {
        setError(
          isRpcError(cause)
            ? errorText(cause)
            : sent
              ? "Couldn’t confirm the push result. Check the refreshed status before retrying."
              : "Couldn’t verify workspace status. Refresh to try again.",
        );
      }
    } finally {
      inFlight.current = false;
      if (mounted.current) {
        setBusy(false);
        if (!completed) refresh();
      }
    }
  };

  if (result) {
    return (
      <div className="mobile-review">
        <section className="mobile-review-confirm" role="status">
          <h3>{result.commit ? "Committed and pushed" : "Pushed"}</h3>
          <p>
            Pushed to <code dir="ltr">origin/{result.branch}</code>.
          </p>
          {result.commit && (
            <p>
              Commit <code dir="ltr">{result.commit}</code>
            </p>
          )}
        </section>
        <div className="mobile-review-actions">
          <button type="button" className="mobile-review-primary" onClick={onDone}>
            Done
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="mobile-review">
      {project?.git !== true ? (
        <p>
          {project ? "This project has no Git repository." : "Project details are unavailable."}
        </p>
      ) : (
        <>
          <button
            type="button"
            className="mobile-review-refresh"
            disabled={!online || busy}
            onClick={() => {
              setError(null);
              refresh();
            }}
          >
            Refresh changes
          </button>
          {blocked && <p role="status">{blocked}</p>}
          {error && (
            <p className="mobile-review-error" role="alert">
              {error}
            </p>
          )}
          {online && reachable && !workspace?.push && (
            <p>This server doesn’t report Git status or support pushing from this session.</p>
          )}
          {mayReadStatus &&
            status === null &&
            (loaded.state === "error" ? (
              <p role="alert">Couldn’t load Git status. Refresh to try again.</p>
            ) : (
              <p role="status">Loading Git status…</p>
            ))}
          {status && <WorkspaceStatus status={status} outgoing={outgoing} worktree={worktree} />}
          {mayRead && workspace?.checkpoints && (
            <SessionDiff
              key={snapshot}
              client={client}
              sessionId={session.id}
              snapshot={snapshot}
            />
          )}
          {mayRead && !workspace?.checkpoints && (
            <p>Checkpoint diffs are unavailable for this session.</p>
          )}
          {status && (blocked === null || busy) && (
            <section className="mobile-review-confirm">
              <h3>{finish?.title ?? action}</h3>
              {changed > 0 && (
                <p>
                  The commit includes all {count(changed, "uncommitted file")} in this workspace.
                  {!worktree &&
                    " This shared checkout can contain changes from other work or from before the session."}
                </p>
              )}
              {worktree && (
                <p>
                  The server rebases the session commits onto the latest <code>origin/main</code>{" "}
                  and pushes directly to <code>main</code>.
                </p>
              )}
              {finish && <p>The session stays open until the new commit reaches main.</p>}
              {changed > 0 && (
                <label>
                  Commit message
                  <textarea
                    rows={3}
                    value={message}
                    disabled={busy || confirmingNow}
                    onChange={(event) => setMessage(event.currentTarget.value)}
                  />
                </label>
              )}
              <div className="mobile-review-actions">
                {confirmingNow ? (
                  <>
                    <button type="button" disabled={busy} onClick={() => setConfirming(null)}>
                      Edit review
                    </button>
                    <button
                      type="button"
                      className="mobile-review-primary"
                      disabled={!ready}
                      aria-busy={busy}
                      onClick={() => void submit()}
                    >
                      {busy ? "Pushing…" : `Confirm ${action.toLowerCase()}`}
                    </button>
                  </>
                ) : (
                  <button
                    type="button"
                    className="mobile-review-primary"
                    disabled={!ready}
                    onClick={() => setConfirming(status)}
                  >
                    Review {action.toLowerCase()}
                  </button>
                )}
              </div>
              {busy && <p role="status">Sending to the server…</p>}
            </section>
          )}
        </>
      )}
    </div>
  );
}

function WorkspaceStatus({
  status,
  outgoing,
  worktree,
}: {
  status: WorkspaceStatusResult;
  outgoing: number;
  worktree: boolean;
}) {
  const files = status.files ?? [];
  const commits = status.commits ?? [];
  return (
    <>
      {status.branch && (
        <dl className="mobile-review-target">
          <dt>Branch</dt>
          <dd>
            <code dir="ltr">{status.branch}</code>
          </dd>
          {status.remote && (
            <>
              <dt>Push to</dt>
              <dd>
                <code dir="ltr">origin/{worktree ? "main" : status.branch}</code>
                <small dir="ltr">{status.remote.key}</small>
              </dd>
            </>
          )}
        </dl>
      )}
      <details className="mobile-review-list" open={status.changed > 0}>
        <summary>{count(status.changed, "uncommitted file")}</summary>
        {files.length > 0 && (
          <ul>
            {files.map((file) => (
              <li key={file.path}>
                <code dir="auto">{file.path}</code>
                <small>{file.change}</small>
              </li>
            ))}
          </ul>
        )}
        {files.length < status.changed && (
          <p>
            The server lists {files.length} of {status.changed} files.
          </p>
        )}
      </details>
      {status.remote && (
        <details className="mobile-review-list">
          <summary>{count(outgoing, "unpushed commit")}</summary>
          {commits.length > 0 && (
            <ul>
              {commits.map((commit) => (
                <li key={commit.id}>
                  <code>{commit.id.slice(0, 7)}</code> {commit.subject}
                </li>
              ))}
            </ul>
          )}
          {commits.length < outgoing && (
            <p>
              The server lists {commits.length} of {outgoing} commits.
            </p>
          )}
        </details>
      )}
    </>
  );
}
