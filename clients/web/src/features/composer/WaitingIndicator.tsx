// A small, non-blocking notice in the corner of every view while the session being viewed
// waits for the person (an open permission request or question). "Show me" goes to the
// conversation and moves the focus to the first card. Other waiting sessions are named by
// the frame's own waiting bar.

import type { SessionId } from "@agentcode/protocol";
import { Button, Icon, navigate, pathOf, useSessionView } from "../../common";
import type { GlobalProps } from "../../extensions/types";
import { requestCardFocus } from "./request-state";

export function WaitingIndicator({ openSessionId }: GlobalProps) {
  if (openSessionId === null) return null;
  return <SessionWaiting key={openSessionId} sessionId={openSessionId} />;
}

function SessionWaiting({ sessionId }: { readonly sessionId: SessionId }) {
  const view = useSessionView(sessionId);
  const count = view.openRequests.length;
  if (count === 0) return null;
  return (
    <div className="pointer-events-none fixed right-4 bottom-24 z-40 flex justify-end">
      <div
        role="status"
        className="pointer-events-auto flex items-center gap-2 rounded-full border border-warn/60 bg-surface py-1 pr-1 pl-3 text-sm shadow-lg"
        data-testid="waiting-indicator"
      >
        <Icon name="alert" className="text-warn" />
        <span>
          {count === 1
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
