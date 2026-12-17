// `gr` (docs/keyboard.md 3.1): to the request that has waited longest, in the open session,
// else in another session waiting for an answer. Mounted on every route (a global
// component) and draws nothing. The card takes the cursor through the same path as the
// waiting indicator's "Show me".

import type { SessionId } from "@agentcode/protocol";
import { navigate, pathOf, useOpenRequests } from "../../common";
import { defineKeys, useKeys, useKeysEnabled } from "../../common/hooks/keys";
import type { GlobalProps } from "../../extensions/types";
import { rememberCursor, requestCardFocus } from "./request-state";

export const JUMP_KEYS = defineKeys({
  section: "Anywhere",
  keys: {
    gr: "To the request that has waited longest: in this session, else in another",
  },
});

export function RequestJump({ openSessionId, serverView }: GlobalProps) {
  if (openSessionId === null) return <Jump here={null} serverView={serverView} />;
  return <SessionJump key={openSessionId} sessionId={openSessionId} serverView={serverView} />;
}

function SessionJump({
  sessionId,
  serverView,
}: {
  readonly sessionId: SessionId;
  readonly serverView: GlobalProps["serverView"];
}) {
  const openRequests = useOpenRequests(sessionId);
  return (
    <Jump here={{ id: sessionId, waiting: openRequests.length > 0 }} serverView={serverView} />
  );
}

function Jump({
  here,
  serverView,
}: {
  readonly here: { readonly id: SessionId; readonly waiting: boolean } | null;
  readonly serverView: GlobalProps["serverView"];
}) {
  const enabled = useKeysEnabled();
  useKeys(
    JUMP_KEYS,
    {
      keys: {
        gr: ({ target, say }) => {
          const other = serverView.sessions
            .filter((s) => s.status === "waiting" && !s.archived && s.id !== here?.id)
            .sort((a, b) => Date.parse(a.updated_at) - Date.parse(b.updated_at))[0];
          const to = here?.waiting === true ? here.id : (other?.id ?? null);
          if (to === null) {
            say("No request is waiting");
            return;
          }
          rememberCursor(target);
          // The session's conversation, where its cards are.
          navigate(pathOf("s", to));
          requestCardFocus(to);
        },
      },
    },
    { enabled },
  );
  return null;
}
