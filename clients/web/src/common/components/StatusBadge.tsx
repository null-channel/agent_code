// A session's status as a coloured dot with a label. `waiting` (a request is open) is the
// one that asks for attention.

import type { SessionStatus } from "@agentcode/protocol";
import { own } from "../lookup";
import { cx } from "./cx";

const COLOURS: Readonly<Record<string, string>> = {
  idle: "bg-muted",
  running: "bg-ok motion-safe:animate-pulse",
  waiting: "bg-warn",
  error: "bg-danger",
  closed: "bg-muted",
};

const LABELS: Readonly<Record<string, string>> = {
  idle: "Idle",
  running: "Running",
  waiting: "Waiting for you",
  error: "Error",
  closed: "Closed",
};

/** A label for a session status; an unknown status is shown as it is. */
export function statusLabel(status: SessionStatus, unread = false): string {
  if (unread) return "Finished, unread";
  return own(LABELS, status) ?? status;
}

export function StatusDot({
  status,
  unread = false,
  className,
}: {
  readonly status: SessionStatus;
  readonly unread?: boolean;
  readonly className?: string;
}) {
  return (
    <span
      aria-hidden="true"
      title={statusLabel(status, unread)}
      className={cx(
        "inline-block h-2 w-2 shrink-0 rounded-full",
        unread ? "bg-accent" : (own(COLOURS, status) ?? "bg-muted"),
        className,
      )}
    />
  );
}

export function StatusBadge({
  status,
  unread = false,
}: {
  readonly status: SessionStatus;
  readonly unread?: boolean;
}) {
  return (
    <span
      className="inline-flex items-center gap-1.5 rounded-full border border-line px-2 py-0.5 text-xs"
      data-status={status}
    >
      <StatusDot status={status} unread={unread} />
      {statusLabel(status, unread)}
    </span>
  );
}
