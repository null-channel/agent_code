// A small, non-blocking notice while the session being viewed waits for the person (an open
// permission request or question) and its cards are not on screen (another tab of the
// session, or scrolled away). It sits at the top of the window, so it never covers the
// prompt box. "Show me" goes to the conversation and moves the focus to the first card.
// Other waiting sessions are named by the frame's own waiting bar.

import type { SessionId } from "@agentcode/protocol";
import { useSyncExternalStore } from "react";
import { Button, Icon, navigate, pathOf, useSessionView } from "../../common";
import { isAsyncQuestion } from "../../common/requests";
import type { GlobalProps } from "../../extensions/types";
import { areCardsInView, onCardsInView, requestCardFocus } from "./request-state";

export function WaitingIndicator({ openSessionId }: GlobalProps) {
  if (openSessionId === null) return null;
  return <SessionWaiting key={openSessionId} sessionId={openSessionId} />;
}

function SessionWaiting({ sessionId }: { readonly sessionId: SessionId }) {
  const view = useSessionView(sessionId);
  const seen = useSyncExternalStore(onCardsInView, () => areCardsInView(sessionId));
  const count = view.openRequests.length;
  if (count === 0 || seen) return null;
  return (
    // Below the top bar on phones; on wider screens at the top right, over the session's own
    // "waiting" status. Never over the prompt box.
    <div className="pointer-events-none fixed inset-x-0 top-14 z-40 flex justify-center px-2 md:top-2 md:justify-end md:px-4">
      <div
        role="status"
        className="pointer-events-auto flex max-w-full items-center gap-2 rounded-full border border-warn/60 bg-surface py-1 pr-1 pl-3 text-sm shadow-lg"
        data-testid="waiting-indicator"
      >
        <Icon name="alert" className="shrink-0 text-warn" />
        <span className="min-w-0 truncate">
          {view.openRequests.every(isAsyncQuestion)
            ? "The agent has a question and is still working"
            : count === 1
              ? "This session is waiting for your answer"
              : `This session is waiting for ${count} answers`}
        </span>
        <Button
          size="sm"
          variant="primary"
          onClick={() => {
            navigate(pathOf("s", sessionId));
            requestCardFocus(sessionId);
          }}
        >
          Show me
        </Button>
      </div>
    </div>
  );
}
