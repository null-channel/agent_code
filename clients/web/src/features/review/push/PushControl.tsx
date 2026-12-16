// A session's Push button, where its changes are shown: the label says what there is to do
// ("Commit 3 files and push", "Push", "Pushed"), and behind its `⋯` are "Push after every
// turn" and, where the status allows, "Open pull request". Both open the dialog
// (`PushDialog.tsx`) that lists what will be committed and pushed and takes the message;
// nothing is pushed before that dialog is answered. A failed push, asked for there or
// automatic, is shown in one line under the button until the next push or until dismissed.
//
// The first manual workflow takes the primary position, moving Push into the menu.
// Manual workflows also work in sessions without a git remote.

import { Icon, IconButton, Menu, type MenuItem, UntrustedLink } from "../../../common";
import { Button } from "../../../common/components/Button";
import type { SessionFeatureProps } from "../../../extensions/types";
import { useManualWorkflows } from "../workflows/manual";
import { dismissNotice, openPushDialog, setAutoPush } from "./state";
import { pushLabel, usePush, usePushCapable } from "./use-push";

export function PushControl(props: SessionFeatureProps) {
  const capable = usePushCapable(props);
  const { status, state, autoPush } = usePush(props, capable);
  const workflows = useManualWorkflows(props, state.busy !== null, status);
  const [primary, ...other] = workflows.items;
  if (status === null && !primary) return workflows.feedback;

  const { view, session, call } = props;
  const lastPush = view.lastPush;
  const lastAt = lastPush?.at ?? null;
  const running = view.runningTurn !== null;
  const { label, todo } =
    status === null
      ? { label: "Push", todo: false }
      : pushLabel(status, session.workspace.mode === "worktree");
  const busyLabel =
    state.busy === "push"
      ? "Pushing…"
      : state.busy === "pull_request"
        ? "Opening pull request…"
        : null;

  const items: MenuItem[] =
    status === null
      ? []
      : [
          {
            id: "auto-push",
            label: "Push after every turn",
            checked: autoPush,
            disabled: state.busy !== null,
            onSelect: () => void setAutoPush(call, session.id, !autoPush),
          },
        ];
  if (primary && status)
    items.unshift({
      id: "push",
      label,
      disabled: !todo || running || state.busy !== null,
      onSelect: () => openPushDialog(session.id, "push"),
    });
  items.unshift(...other);
  if (status?.pull_requests === true) {
    items.push({
      id: "pull-request",
      label: "Open pull request",
      icon: "external",
      disabled: state.busy !== null || running,
      onSelect: () => openPushDialog(session.id, "pull_request"),
    });
  }

  // A failed automatic push is shown from the session's last `workspace.pushed`.
  const automaticError =
    lastPush?.error !== undefined &&
    lastPush.automatic === true &&
    lastPush.at !== state.dismissedPushAt
      ? `Automatic push failed: ${lastPush.error}`
      : null;
  const notice =
    state.notice ??
    (automaticError !== null ? { kind: "error" as const, text: automaticError } : null);

  return (
    <>
      <div data-testid="push-control" className="flex shrink-0 items-center">
        <Button
          size="sm"
          data-testid="push-button"
          className={items.length > 0 ? "rounded-r-none" : ""}
          disabled={primary?.disabled ?? (!todo || running || state.busy !== null)}
          aria-busy={busyLabel !== null}
          onClick={primary?.onSelect ?? (() => openPushDialog(session.id, "push"))}
        >
          {busyLabel ?? primary?.label ?? label}
        </Button>
        {items.length > 0 && (
          <Menu
            label={<Icon name="more" size={14} />}
            ariaLabel={primary ? "More actions" : "More push actions"}
            align="end"
            items={items}
            triggerClassName="inline-flex h-7 w-7 items-center justify-center rounded-r-md border border-l-0 border-line bg-surface text-muted hover:bg-raised hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
          />
        )}
      </div>
      {workflows.feedback}
      {notice !== null ? (
        <div className="flex basis-full items-start gap-2 text-sm">
          {notice.kind === "error" ? (
            <p
              role="alert"
              data-testid="push-error"
              className="min-w-0 flex-1 break-words text-danger"
            >
              {notice.text}
            </p>
          ) : (
            <p data-testid="push-pull-request" className="min-w-0 flex-1 truncate">
              Pull request: <UntrustedLink href={notice.url}>{notice.url}</UntrustedLink>
            </p>
          )}
          <IconButton
            icon="close"
            size="sm"
            label="Dismiss"
            onClick={() => dismissNotice(session.id, lastAt)}
          />
        </div>
      ) : null}
    </>
  );
}
