import type { SessionView } from "@agentcode/client";
import type { SessionSummary } from "@agentcode/protocol";
import { useEffect } from "react";
import { StatusDot, statusLabel } from "../../common/components/StatusBadge";
import { useApp, useServerView, useStore } from "../../common/hooks/app";
import { useWorkflowActivity } from "../../common/WorkflowActivity";
import { isUnread } from "../connection/session-reviews";

function useUnread(session: SessionSummary) {
  const pending = useStore(useApp().serverSessions.reviews.pending);
  return isUnread(session, pending);
}

export function SessionDot({
  session,
  workflowLabelVisible = false,
}: {
  readonly session: SessionSummary;
  readonly workflowLabelVisible?: boolean;
}) {
  const unread = useUnread(session);
  const workflow = useWorkflowActivity(session.id);
  if (workflow && !unread && session.status === "idle") {
    return (
      <>
        <span
          aria-hidden="true"
          title={workflow.label}
          className="h-2 w-2 shrink-0 rounded-full bg-accent ring-2 ring-accent/25"
        />
        {!workflowLabelVisible && <span className="sr-only">{workflow.label}</span>}
      </>
    );
  }
  return (
    <>
      <StatusDot status={session.status} unread={unread} />
      <span className="sr-only">{statusLabel(session.status, unread)}</span>
    </>
  );
}

/** A selected row alone doesn't mean the result is on screen. Wait for the
 * conversation and the server feed to agree that the turn has ended. */
export function useConversationReview(session: SessionSummary, view: SessionView, shown: boolean) {
  const { reviews } = useApp().serverSessions;
  const server = useServerView();
  const unread = useUnread(session);
  const ready =
    shown &&
    unread &&
    view.sync === "synced" &&
    view.unreachable === null &&
    server.sync === "synced" &&
    server.sessions.some((s) => s.id === session.id && s.status === session.status);

  useEffect(() => {
    if (!ready) return;
    const mark = () => {
      if (!document.hidden && document.hasFocus()) reviews.reviewed(session.id);
    };
    mark();
    window.addEventListener("focus", mark);
    document.addEventListener("visibilitychange", mark);
    return () => {
      window.removeEventListener("focus", mark);
      document.removeEventListener("visibilitychange", mark);
    };
  }, [ready, reviews, session.id]);
  return unread;
}
