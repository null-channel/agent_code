// A line over the main area naming the sessions waiting for an answer, other than the one
// open, so a request is never missed from another view.

import type { SessionId } from "@agentcode/protocol";
import { Link } from "../../common/components/Link";
import { useServerView } from "../../common/hooks/app";
import { pathOf } from "../router";

const SHOWN = 3;

export function WaitingBar({ openSessionId }: { readonly openSessionId: SessionId | null }) {
  const view = useServerView();
  const waiting = view.sessions.filter(
    (s) => s.status === "waiting" && !s.archived && s.id !== openSessionId,
  );
  if (waiting.length === 0) return null;
  return (
    <div
      className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-warn/40 bg-warn/10 px-4 py-1.5 text-sm"
      data-testid="waiting-bar"
    >
      <span className="font-medium">
        {waiting.length === 1 ? "A session is" : `${waiting.length} sessions are`} waiting for you:
      </span>
      {waiting.slice(0, SHOWN).map((s) => (
        <Link key={s.id} to={pathOf("s", s.id)} className="text-accent underline">
          {s.title ?? "Untitled session"}
        </Link>
      ))}
      {waiting.length > SHOWN ? (
        <span className="text-muted">and {waiting.length - SHOWN} more</span>
      ) : null}
    </div>
  );
}
