// The sessions of a project's page: those of every checkout of it, newest first. A session
// on another computer names it; one whose computer is not connected is dimmed.

import { type RepoGroup, sessionReachable, sessionsOfGroup } from "@agentcode/client";
import { cx } from "../../common/components/cx";
import { Link } from "../../common/components/Link";
import { RelativeTime } from "../../common/components/RelativeTime";
import { StatusDot } from "../../common/components/StatusBadge";
import { useServerView } from "../../common/hooks/app";
import { rowAttrs } from "../../common/hooks/keys";
import { useOtherComputer } from "../../common/run-on/run-on";
import { Revealed } from "../../common/text/Revealed";
import { pathOf } from "../router";

export function ProjectSessions({ group }: { readonly group: RepoGroup }) {
  const view = useServerView();
  const otherComputer = useOtherComputer();
  const sessions = sessionsOfGroup(view, group).filter((s) => !s.archived);
  return (
    <section aria-label="Sessions" className="flex flex-col gap-2">
      <h2 className="text-sm font-semibold">Sessions ({sessions.length})</h2>
      {sessions.length === 0 ? (
        <p className="text-sm text-muted">No sessions yet.</p>
      ) : (
        <ul className="flex flex-col">
          {sessions.map((s) => {
            const away = !sessionReachable(view, s);
            const computer = otherComputer(s);
            return (
              <li key={s.id} {...rowAttrs(s.id, { copy: s.title ?? "Untitled session" })}>
                <Link
                  to={pathOf("s", s.id)}
                  className={cx(
                    "flex items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-raised",
                    away && "opacity-60",
                  )}
                  {...(away ? { title: "Its computer is not connected" } : {})}
                >
                  <StatusDot status={s.status} />
                  <span className="min-w-0 flex-1 truncate">
                    <Revealed text={s.title ?? "Untitled session"} />
                  </span>
                  <span className="shrink-0 text-xs text-muted">
                    {computer !== null ? (
                      <span data-testid="session-computer">on {computer} · </span>
                    ) : null}
                    <RelativeTime ts={s.updated_at ?? s.created_at} />
                  </span>
                </Link>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
