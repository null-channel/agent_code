// What a push will do, looked over before it runs. Opened by the Push button, by "Open pull
// request" behind its `⋯`, and by `:push` and `:pr`. It lists the files that are not
// committed yet, with the message their commit will get, and the commits that are not on the
// remote yet (`workspace/status` with `detail`); for a pull request it takes the title, the
// description and whether it is a draft. Nothing is committed or pushed until its button is
// pressed.
//
// While the push runs the dialog stays open; it closes when the push worked. A push that
// failed keeps it open with the reason, and what is listed is read again, because the commit
// may have been made before the push was refused. Closing it does not stop a push under way.
//
// In the commit message, Enter pushes and Shift+Enter starts a line, as in the prompt.

import type { SessionView } from "@agentcode/client";
import type { Session, WorkspacePushResult, WorkspaceStatusResult } from "@agentcode/protocol";
import { type KeyboardEvent, useEffect, useId, useRef, useState } from "react";
import {
  Button,
  Dialog,
  RelativeTime,
  ScrollArea,
  TextAreaField,
  TextField,
  useStore,
} from "../../../common";
import type { Call } from "../../../extensions/types";
import { ChangeBadge } from "../diff/DiffView";
import { useLoad } from "../shared/load";
import { LoadState } from "../shared/ui";
import { finishLabel } from "../workflows/model";
import { suggestCommitMessage } from "./commit-message";
import { type PushDialogMode, pullRequest, push, pushStore } from "./state";
import { pushLabel, useOpenOutside } from "./use-push";

/** "1 file", "3 files". */
function count(n: number, one: string, many: string): string {
  return n === 1 ? `1 ${one}` : `${n} ${many}`;
}

/** What is listed, and how many there are in all. */
function Listed({
  label,
  total,
  shown,
  children,
}: {
  readonly label: string;
  readonly total: number;
  readonly shown: number;
  readonly children: React.ReactNode;
}) {
  return (
    <section aria-label={label} className="flex flex-col gap-1">
      <h3 className="font-medium">{label}</h3>
      {shown > 0 ? (
        <ScrollArea label={label} className="max-h-40 overflow-y-auto">
          <ul className="flex flex-col gap-1">{children}</ul>
        </ScrollArea>
      ) : null}
      {shown > 0 && total > shown ? (
        <p className="text-xs text-muted">and {total - shown} more</p>
      ) : null}
    </section>
  );
}

export function PushDialog({
  mode,
  view,
  session,
  call,
  onClose,
}: {
  readonly mode: PushDialogMode | { finish: (message: string) => Promise<WorkspacePushResult> };
  readonly view: SessionView;
  readonly session: Session;
  readonly call: Call;
  readonly onClose: () => void;
}) {
  const state = useStore(pushStore(session.id));
  const openOutside = useOpenOutside();
  const formId = useId();
  const lastAt = view.lastPush?.at ?? null;
  const running = view.runningTurn !== null;
  const forPullRequest = mode === "pull_request";
  const finish = typeof mode === "object" ? mode.finish : undefined;
  const worktree = session.workspace.mode === "worktree";
  const toMain = worktree && !forPullRequest;

  const [message, setMessage] = useState(() =>
    forPullRequest ? (session.title ?? "") : suggestCommitMessage(session.title),
  );
  const [body, setBody] = useState("");
  const [draft, setDraft] = useState(false);
  // An earlier failure is under the button already; only one from here is shown here.
  const [tried, setTried] = useState(false);

  const [detail, reload] = useLoad(session.id, () =>
    call("workspace/status", { session_id: session.id, detail: true }),
  );
  // After a push from here, and after one the server made by itself, read it again.
  const trigger = `${state.seq}|${lastAt ?? ""}`;
  const shown = useRef(trigger);
  useEffect(() => {
    if (shown.current === trigger) return;
    shown.current = trigger;
    reload();
  }, [trigger, reload]);

  const status: WorkspaceStatusResult | null = detail.state === "ok" ? detail.value : null;
  const changed = status?.changed ?? 0;
  const files = status?.files ?? [];
  const commits = status?.commits ?? [];
  // A computer running an older agentcode lists nothing: its counts are still shown.
  const unpushed = status?.unpushed ?? Math.max(status?.ahead ?? 0, commits.length);
  const behind = status?.behind ?? 0;
  const todo = status !== null && pushLabel(status, toMain).todo;
  const canSubmit = finish ? changed > 0 && status?.remote !== undefined : forPullRequest || todo;
  const busy = state.busy !== null;
  const writesMessage = !forPullRequest && changed > 0;

  // The message is what there is to write: it takes the focus, its text selected so that
  // typing replaces the suggestion. With nothing to write, the button does.
  const messageField = useRef<HTMLTextAreaElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const placed = useRef(false);
  useEffect(() => {
    if (status === null || placed.current || forPullRequest) return;
    placed.current = true;
    if (writesMessage) {
      messageField.current?.focus();
      messageField.current?.select();
    } else if (todo) {
      button.current?.focus();
    }
  }, [status, writesMessage, todo, forPullRequest]);

  const submit = async () => {
    if (busy || running || status === null || !canSubmit) return;
    setTried(true);
    if (forPullRequest) {
      const url = await pullRequest(call, session.id, lastAt, openOutside, {
        title: message,
        body,
        draft,
      });
      if (url !== null) onClose();
    } else if (todo) {
      // With nothing to commit there is no message to give.
      const result = await push(call, session.id, lastAt, writesMessage ? message : "", finish);
      if (result !== null) onClose();
    }
  };

  const onMessageKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
    e.preventDefault();
    void submit();
  };

  const branch = status?.branch ?? null;
  const remote = status?.remote;
  const destination = toMain ? "main" : branch;
  const action = finish
    ? finishLabel
    : forPullRequest
      ? "Open pull request"
      : changed > 0
        ? "Commit and push"
        : "Push";
  const working =
    state.busy === "pull_request"
      ? "Opening pull request…"
      : state.busy === "push"
        ? "Pushing…"
        : null;
  const failure = tried && state.notice?.kind === "error" ? state.notice.text : null;
  const title = session.title ?? "agentcode session";

  return (
    <Dialog
      open
      onClose={onClose}
      title={finish ? finishLabel : forPullRequest ? "Open pull request" : "Push"}
      {...(remote && { description: remote.key })}
      footer={
        <>
          <Button onClick={onClose}>{working !== null ? "Close" : "Cancel"}</Button>
          <Button
            ref={button}
            variant="primary"
            type="submit"
            form={formId}
            data-testid="push-confirm"
            disabled={busy || running || status === null || !canSubmit}
            aria-busy={working !== null}
          >
            {working ?? action}
          </Button>
        </>
      }
    >
      <form
        id={formId}
        data-testid="push-dialog"
        className="flex flex-col gap-3 text-sm"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {branch && remote ? (
          <dl className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-3 gap-y-1">
            <dt className="text-muted">From</dt>
            <dd className="break-all font-mono text-xs">{branch}</dd>
            <dt className="text-muted">Push to</dt>
            <dd className="justify-self-start break-all rounded bg-accent/10 px-2 py-1 font-mono text-xs font-medium text-accent">
              origin/{destination}
            </dd>
          </dl>
        ) : null}
        {forPullRequest ? (
          <>
            <TextField
              label="Title"
              value={message}
              placeholder={title}
              disabled={busy}
              onChange={(e) => setMessage(e.target.value)}
            />
            <TextAreaField
              label="Description"
              rows={4}
              value={body}
              disabled={busy}
              onChange={(e) => setBody(e.target.value)}
            />
            <label className="inline-flex items-center gap-1.5 self-start">
              <input
                type="checkbox"
                checked={draft}
                disabled={busy}
                onChange={(e) => setDraft(e.target.checked)}
              />
              Draft
            </label>
          </>
        ) : null}
        {writesMessage ? (
          <TextAreaField
            ref={messageField}
            label="Commit message"
            rows={3}
            value={message}
            placeholder={title}
            disabled={busy}
            onChange={(e) => setMessage(e.target.value)}
            onKeyDown={onMessageKey}
          />
        ) : null}
        {toMain && canSubmit ? (
          <p>Rebase the session commits onto the latest origin/main and push directly to main.</p>
        ) : null}
        <LoadState loaded={detail} what="what will be pushed" />
        {changed > 0 ? (
          <Listed
            label={`${count(changed, "file", "files")} to commit`}
            total={changed}
            shown={files.length}
          >
            {files.map((f) => (
              <li key={f.path} className="flex items-center gap-2">
                <ChangeBadge change={f.change} />
                <span className="min-w-0 flex-1 truncate font-mono text-xs">{f.path}</span>
              </li>
            ))}
          </Listed>
        ) : null}
        {unpushed > 0 ? (
          <Listed
            label={`${count(unpushed, "commit", "commits")} ${worktree && forPullRequest ? "ahead of main" : "to push"}`}
            total={unpushed}
            shown={commits.length}
          >
            {commits.map((c) => (
              <li key={c.id} className="flex items-baseline gap-2">
                <span className="shrink-0 font-mono text-xs text-muted">{c.id.slice(0, 7)}</span>
                <span className="min-w-0 flex-1 truncate">{c.subject}</span>
                <span className="shrink-0 text-xs text-muted">
                  {c.author} · <RelativeTime ts={c.at} />
                </span>
              </li>
            ))}
          </Listed>
        ) : null}
        {finish && status !== null ? (
          <p className="text-muted">
            {changed === 0
              ? "Nothing to commit. The session stays open."
              : "The session stays open until the new commit reaches main."}
          </p>
        ) : status !== null && !todo && !forPullRequest ? (
          <p className="text-muted">
            Nothing to push
            {toMain
              ? " to main"
              : branch !== null
                ? `: ${branch} is up to date with its remote`
                : ""}
            .
          </p>
        ) : null}
        {!toMain && behind > 0 ? (
          <p className="text-warn">
            The remote has {count(behind, "commit", "commits")} this branch lacks. The push will be
            refused until they are brought in.
          </p>
        ) : null}
        {running ? (
          <p className="text-warn">A turn is running. Wait for it to finish before pushing.</p>
        ) : null}
        {working !== null ? (
          <p role="status" className="sr-only">
            {working}
          </p>
        ) : null}
        {failure !== null ? (
          <p role="alert" data-testid="push-dialog-error" className="break-words text-danger">
            {failure}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}
