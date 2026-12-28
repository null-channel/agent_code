// The session's Changes tab: the files changed since the session began or by one turn, each
// with its added and removed counts and its diff (`workspace/diff`), and a revert to before
// any turn. On a project without checkpoints it says so instead.
//
// For the Vim keys it is two panes, the turns and the files; `:diff` (from `SessionCommands`)
// chooses the turn shown.

import type { Turn, TurnId } from "@agentcode/protocol";
import { useEffect, useRef, useState } from "react";
import { Button, cx, hasScope, useStore } from "../../../common";
import { PanelDivider } from "../../../common/components/PanelDivider";
import { paneAttrs, rowAttrs, useKeys } from "../../../common/hooks/keys";
import type { SessionFeatureProps } from "../../../extensions/types";
import { LineCounts } from "../diff/DiffView";
import { CHANGES_KEYS } from "../keys";
import { PushControl } from "../push/PushControl";
import { isNoCheckpoints } from "../shared/load";
import { changesRequests, focusSoon } from "../shared/requests";
import { LoadState } from "../shared/ui";
import { useReviewDiff } from "./Comparison";
import { FileList } from "./FileList";
import { RevertDialog } from "./RevertDialog";
import { canRevertTo, changesKey, promptSnippet, turnName } from "./turns";

/** What the diff is of: the whole session or one turn. */
type Selection = "session" | TurnId;

export function NoCheckpoints() {
  return (
    <div role="note" className="mx-auto max-w-2xl p-6 text-sm">
      <h2 className="mb-1 font-semibold">No checkpoints for this project</h2>
      <p className="text-muted">
        The server takes checkpoints only in git repositories, and this project has none. Without
        them there are no diffs to review and nothing to revert to. Make the project a git
        repository to review and revert changes in new sessions.
      </p>
    </div>
  );
}

export function ChangesTab(props: SessionFeatureProps) {
  const { view, session, capabilities, call, scopes, serverCapabilities } = props;
  const [selected, setSelected] = useState<Selection>("session");
  const [reverting, setReverting] = useState<Turn | null>(null);

  const turns = view.turns.map((t) => t.turn);
  const hasCheckpoints =
    serverCapabilities.workspace.checkpoints &&
    (turns.length === 0 || turns.some((t) => t.checkpoint !== undefined));
  const turn = selected === "session" ? undefined : turns.find((t) => t.id === selected);
  const sel: Selection = turn === undefined ? "session" : turn.id;
  const pending = turn !== undefined && turn.checkpoint?.after === undefined;

  const key = !hasCheckpoints || pending ? null : `${session.id}|${sel}|${changesKey(view)}`;
  const { diff, reload, chooser, branch } = useReviewDiff(
    key,
    call,
    turn === undefined
      ? { session_id: session.id }
      : { session_id: session.id, from: turn.id, to: turn.id },
  );

  // `:diff [turn]`: show that turn, the cursor on its row.
  const request = useStore(changesRequests.store);
  const turnsPane = useRef<HTMLElement>(null);
  useEffect(() => {
    const r = request;
    if (r === null || r.session !== session.id) return;
    changesRequests.done();
    const id = r.index === null ? null : turns.find((t) => t.index === r.index)?.id;
    setSelected(id ?? "session");
    focusSoon(() =>
      turnsPane.current?.querySelector<HTMLElement>(`[data-keys-row="${id ?? "session"}"]`),
    );
  }, [request, session.id, turns]);

  useKeys(CHANGES_KEYS, {
    keys: { R: { when: () => key !== null, run: reload } },
  });

  if (!hasCheckpoints || (diff.state === "error" && isNoCheckpoints(diff.error))) {
    return <NoCheckpoints />;
  }

  const canOperate = hasScope(scopes, "operate");
  const heading = branch
    ? turn === undefined
      ? "Branch changes"
      : `Branch changes through ${turnName(turn).toLowerCase()}`
    : turn === undefined
      ? "Changes since the session began"
      : `Changes in ${turnName(turn).toLowerCase()}`;

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-4 p-4 lg:flex-row lg:gap-0">
      <nav
        id="review-turns"
        ref={turnsPane}
        aria-label="Turns"
        className="flex shrink-0 flex-col gap-1 min-w-0 lg:w-[var(--panel-turns,18rem)] lg:border-r lg:border-line lg:pr-2"
        {...paneAttrs("changes-turns")}
      >
        <button
          type="button"
          aria-current={sel === "session" ? "true" : undefined}
          onClick={() => setSelected("session")}
          {...rowAttrs("session")}
          className={cx(
            "rounded-md px-2 py-1.5 text-left text-sm hover:bg-raised",
            sel === "session" && "bg-raised font-medium",
          )}
        >
          Whole session
        </button>
        {chooser && (
          <p className="px-2 text-xs text-muted">Turn counts include all workspace changes.</p>
        )}
        <ul className="flex flex-col gap-1">
          {view.turns.map((tv) => {
            const t = tv.turn;
            const snippet = promptSnippet(tv);
            const changes = t.usage.changes;
            return (
              <li
                key={t.id}
                data-turn={t.id}
                className={cx("rounded-md", sel === t.id && "bg-raised")}
              >
                <button
                  type="button"
                  aria-current={sel === t.id ? "true" : undefined}
                  onClick={() => setSelected(t.id)}
                  className="flex w-full flex-col rounded-md px-2 py-1.5 text-left hover:bg-raised"
                  {...rowAttrs(t.id)}
                >
                  <span className="flex items-center gap-2 text-sm">
                    <span className={cx(sel === t.id && "font-medium")}>{turnName(t)}</span>
                    {t.rewound_at !== undefined ? (
                      <span className="rounded border border-line px-1 text-xs text-muted">
                        undone
                      </span>
                    ) : null}
                    {t.status === "running" ? (
                      <span className="text-xs text-muted">running</span>
                    ) : null}
                    <span className="flex-1" />
                    {changes !== undefined ? (
                      <LineCounts added={changes.added} removed={changes.removed} />
                    ) : null}
                  </span>
                  {snippet !== "" ? (
                    <span className="truncate text-xs text-muted">{snippet}</span>
                  ) : null}
                </button>
                {canOperate && canRevertTo(t) ? (
                  <div className="px-2 pb-1.5">
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={`Revert to before ${turnName(t).toLowerCase()}`}
                      onClick={() => setReverting(t)}
                    >
                      Revert to before this turn
                    </Button>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
        {view.hasOlder ? (
          <p className="px-2 text-xs text-muted">Older turns are not loaded.</p>
        ) : null}
      </nav>
      <PanelDivider
        panel="turns"
        controls="review-turns"
        label="Resize turn list"
        edge="right"
        minPx={136}
        maxPercent={45}
        className="hidden lg:block"
      />

      <section
        aria-label={heading}
        className="flex min-w-0 flex-1 flex-col gap-3 lg:pl-2"
        {...paneAttrs("changes-files")}
      >
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="flex-1 text-sm font-semibold">{heading}</h2>
          <Button size="sm" icon="refresh" onClick={reload} disabled={key === null}>
            Refresh
          </Button>
          <PushControl {...props} />
        </div>
        {chooser}
        {pending ? (
          <p className="text-sm text-muted">
            This turn is still running. Its changes show when it ends.
          </p>
        ) : null}
        {key !== null ? <LoadState loaded={diff} what="changes" /> : null}
        {diff.state === "ok" && key !== null ? (
          diff.value.files.length === 0 ? (
            <p className="text-sm text-muted">No files changed.</p>
          ) : (
            <FileList files={diff.value.files} label="Changed files" />
          )
        ) : null}
      </section>

      {reverting !== null ? (
        <RevertDialog
          turn={reverting}
          view={view}
          session={session}
          capabilities={capabilities}
          call={call}
          onClose={() => setReverting(null)}
        />
      ) : null}
    </div>
  );
}
