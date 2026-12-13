import type { SessionView } from "@agentcode/client";
import type { SessionSummary } from "@agentcode/protocol";
import { useEffect } from "react";
import { StatusDot, statusLabel } from "../../common/components/StatusBadge";
import { useApp, useServerView, useStore } from "../../common/hooks/app";

function useUnread(session: SessionSummary) {
  const pending = useStore(useApp().serverSessions.reviews.pending);
  return (session.status === "idle" || session.status === "closed") && pending.has(session.id);
}

export function SessionDot({ session }: { readonly session: SessionSummary }) {
  const unread = useUnread(session);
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
