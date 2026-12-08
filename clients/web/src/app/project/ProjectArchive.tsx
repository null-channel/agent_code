// A project's page: archiving the project, or, for an archived one, saying so plainly with
// "Unarchive"; and the project's archived sessions, each with "Unarchive". A project with
// checkouts on several computers is archived and unarchived as one: every checkout.
//
// The server store holds no archived sessions (they are not listed at load), so they are
// listed here when the page shows (`session/list` with `include_archived`). What the store
// holds is newer than that list: a session archived or unarchived while the page is open
// arrives as `session.changed` (or as the answer to this page's own call), and it wins.

import type { AgentClient } from "@agentcode/client";
import type { ProjectId, SessionId, SessionListResult, SessionSummary } from "@agentcode/protocol";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button } from "../../common/components/Button";
import { ControlRow, onControlRowKey } from "../../common/components/ControlRow";
import { Link } from "../../common/components/Link";
import { RelativeTime } from "../../common/components/RelativeTime";
import { type Action, useAction } from "../../common/hooks/action";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { useFocusRescue } from "../../common/hooks/focus";
import { rowAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { errorMessage } from "../../common/trust/trust";
import { pathOf } from "../router";

/** The most pages of `session/list` read for one project's archived sessions. */
const MAX_PAGES = 50;

function newestFirst(a: SessionSummary, b: SessionSummary): number {
  if (a.created_at !== b.created_at) return a.created_at < b.created_at ? 1 : -1;
  return a.id < b.id ? 1 : a.id > b.id ? -1 : 0;
}

/** Whether the connection may change things (`operate`). */
function useCanOperate(): boolean {
  return useConnectionInfo()?.scopes.includes("operate") ?? false;
}

/** Archives or unarchives every checkout of a project. */
export async function archiveAll(
  call: AgentClient["call"],
  projectIds: readonly string[],
  archived: boolean,
): Promise<void> {
  await Promise.all(
    projectIds.map((id) => call("project/update", { project_id: id as ProjectId, archived })),
  );
}

/** Archive or unarchive the project (every checkout of it). */
export function ProjectArchive({
  projectIds,
  archived,
}: {
  readonly projectIds: readonly string[];
  readonly archived: boolean;
}) {
  const info = useConnectionInfo();
  const canOperate = useCanOperate();
  const action = useAction();
  const box = useRef<HTMLElement | null>(null);
  // The button is replaced by its opposite: the focus goes to the new one.
  const rescue = useFocusRescue<HTMLElement>(() => {
    box.current?.querySelector<HTMLElement>("button")?.focus();
  });
  // Not disabled while the call is out (a disabled button drops the focus): a second press
  // does nothing instead.
  const set = (value: boolean) => {
    if (info === null || action.busy) return;
    void action.run(() => archiveAll(info.call, projectIds, value));
  };
  return (
    <section
      ref={(el) => {
        box.current = el;
        rescue(el);
      }}
      aria-label="Archive"
      className="flex flex-col gap-2"
      data-testid="project-archive"
    >
      {archived ? (
        <div className="flex flex-wrap items-center gap-2">
          <p className="flex min-w-60 flex-1 items-start gap-1.5 text-sm">
            <Icon name="archive" className="mt-0.5 shrink-0 text-muted" />
            <span>
              This project is archived. It is left out of the sidebar, with its sessions, and out of
              the projects to start a session in. Nothing is deleted.
            </span>
          </p>
          {canOperate ? (
            <ControlRow id="archive">
              <Button
                icon="archive"
                aria-disabled={action.busy || undefined}
                onClick={() => set(false)}
              >
                {action.busy ? "Unarchiving…" : "Unarchive"}
              </Button>
            </ControlRow>
          ) : null}
        </div>
      ) : canOperate ? (
        <ControlRow id="archive">
          <Button icon="archive" aria-disabled={action.busy || undefined} onClick={() => set(true)}>
            {action.busy ? "Archiving…" : "Archive project"}
          </Button>
        </ControlRow>
      ) : null}
      {action.error !== null ? (
        <p role="alert" className="text-sm text-danger">
          {action.error}
        </p>
      ) : null}
    </section>
  );
}

/**
 * The archived sessions of a project's checkouts: listed once, then kept right by the
 * server store.
 */
export function useArchivedSessions(projectIds: readonly string[]): {
  readonly sessions: readonly SessionSummary[] | null;
  readonly error: string | null;
} {
  const info = useConnectionInfo();
  const call = info?.call;
  const view = useServerView();
  const [listed, setListed] = useState<readonly SessionSummary[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  // One string, so a new array of the same ids does not list again.
  const idsKey = projectIds.join("\n");

  useEffect(() => {
    if (call === undefined) return;
    let live = true;
    (async () => {
      const out: SessionSummary[] = [];
      for (const projectId of idsKey.split("\n")) {
        let cursor: string | undefined;
        for (let page = 0; page < MAX_PAGES; page++) {
          const r: SessionListResult = await call("session/list", {
            project_id: projectId as ProjectId,
            include_archived: true,
            ...(cursor !== undefined ? { cursor } : {}),
          });
          if (Array.isArray(r.items)) out.push(...r.items);
          if (r.next_cursor === undefined || r.next_cursor === null) break;
          cursor = r.next_cursor;
        }
      }
      return out;
    })().then(
      (items) => {
        if (!live) return;
        setListed(items);
        setError(null);
      },
      (e: unknown) => {
        if (live) setError(errorMessage(e));
      },
    );
    return () => {
      live = false;
    };
  }, [call, idsKey]);

  const byProject = view.sessionsByProject;
  const sessions = useMemo(() => {
    if (listed === null) return null;
    const ids = new Set(idsKey.split("\n"));
    const byId = new Map<string, SessionSummary>();
    for (const s of listed) if (ids.has(s.project_id)) byId.set(s.id, s);
    for (const id of ids) for (const s of byProject[id as ProjectId] ?? []) byId.set(s.id, s);
    return Array.from(byId.values())
      .filter((s) => s.archived)
      .sort(newestFirst);
  }, [listed, byProject, idsKey]);
  return { sessions, error };
}

export function ArchivedSessions({ projectIds }: { readonly projectIds: readonly string[] }) {
  const { sessions, error } = useArchivedSessions(projectIds);
  const canOperate = useCanOperate();
  const box = useRef<HTMLElement | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  // Where the last "Unarchive" was, so the focus goes to the row that took its place.
  const lastIndex = useRef(0);
  const rescue = useFocusRescue<HTMLElement>(() => {
    const buttons = Array.from(
      box.current?.querySelectorAll<HTMLElement>("[data-unarchive]") ?? [],
    );
    (buttons[Math.min(lastIndex.current, buttons.length - 1)] ?? heading.current)?.focus();
  });
  return (
    <section
      ref={(el) => {
        box.current = el;
        rescue(el);
      }}
      aria-label="Archived sessions"
      className="flex flex-col gap-2"
    >
      <h2 ref={heading} tabIndex={-1} className="text-sm font-semibold outline-none">
        Archived sessions{sessions !== null ? ` (${sessions.length})` : ""}
      </h2>
      {error !== null ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : sessions === null ? (
        <p role="status" className="text-sm text-muted">
          Loading…
        </p>
      ) : sessions.length === 0 ? (
        <p className="text-sm text-muted">No archived sessions.</p>
      ) : (
        <ul className="flex flex-col gap-1">
          {sessions.map((s, i) => (
            <ArchivedRow
              key={s.id}
              session={s}
              canOperate={canOperate}
              onUnarchive={() => {
                lastIndex.current = i;
              }}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function ArchivedRow({
  session,
  canOperate,
  onUnarchive,
}: {
  readonly session: SessionSummary;
  readonly canOperate: boolean;
  readonly onUnarchive: () => void;
}) {
  const info = useConnectionInfo();
  const action: Action = useAction();
  const title = session.title ?? "Untitled session";
  return (
    <li
      className="flex flex-col gap-1"
      data-session-id={session.id}
      {...rowAttrs(`archived:${session.id}`, { copy: title })}
      onKeyDown={onControlRowKey}
    >
      <div className="flex flex-wrap items-center gap-2">
        <Link
          to={pathOf("s", session.id)}
          className="min-w-0 flex-1 truncate text-sm text-accent hover:underline"
        >
          {title}
        </Link>
        <span className="text-xs text-muted">
          <RelativeTime ts={session.updated_at} />
        </span>
        {canOperate ? (
          <Button
            size="sm"
            data-unarchive=""
            aria-label={`Unarchive ${title}`}
            aria-disabled={action.busy || undefined}
            onClick={() => {
              if (info === null || action.busy) return;
              onUnarchive();
              void action.run(() =>
                info.call("session/update", {
                  session_id: session.id as SessionId,
                  archived: false,
                }),
              );
            }}
          >
            {action.busy ? "Unarchiving…" : "Unarchive"}
          </Button>
        ) : null}
      </div>
      {action.error !== null ? (
        <p role="alert" className="text-xs text-danger">
          {action.error}
        </p>
      ) : null}
    </li>
  );
}
