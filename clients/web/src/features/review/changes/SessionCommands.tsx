// `:diff [turn]` and `:revert [turn]`, live on every tab of an open session: mounted with the
// session's header (it draws nothing there), so the conversation's `gd` can run `diff 3`.
// `:revert` opens the same dialog as the Changes tab's button: it shows what would change and
// asks; nothing is reverted without that answer. `:push` and `:pr` open the dialog the Push
// button opens (drawn here, once per session); with words after them they push at once,
// the words being the commit message or the pull request's title.

import type { Turn } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { hasScope, navigate, pathOf, useStore } from "../../../common";
import { type Say, useKeys } from "../../../common/hooks/keys";
import { QUESTIONS } from "../../../common/questions";
import type { SessionFeatureProps } from "../../../extensions/types";
import { CHANGES_KEYS } from "../keys";
import { PushDialog } from "../push/PushDialog";
import { closePushDialog, openPushDialog, pullRequest, push, pushStore } from "../push/state";
import { useOpenOutside, usePushCapable } from "../push/use-push";
import { changesRequests } from "../shared/requests";
import { RevertDialog } from "./RevertDialog";
import { canRevertTo } from "./turns";

/** The turn numbers people see (`Turn.index + 1`) of the turns that pass `keep`. */
function numbers(turns: readonly Turn[], keep: (t: Turn) => boolean): string[] {
  return turns.filter(keep).map((t) => String(t.index + 1));
}

function changed(t: Turn): boolean {
  const c = t.usage.changes;
  return c !== undefined && (c.files > 0 || c.added > 0 || c.removed > 0);
}

/**
 * The turns with changes: those whose usage counts changed files, or (from an agent that
 * reports no counts) every turn with a checkpoint after it.
 */
function withChanges(turns: readonly Turn[]): (t: Turn) => boolean {
  return turns.some((t) => t.usage.changes !== undefined)
    ? changed
    : (t) => t.checkpoint?.after !== undefined;
}

/** The turn a command's argument names, or undefined after saying why there is none. */
function turnOf(arg: string, turns: readonly Turn[], say: Say): Turn | undefined {
  if (!/^\d+$/.test(arg) || Number(arg) < 1) {
    say(`Not a turn: ${arg}`, { error: true });
    return undefined;
  }
  const turn = turns.find((t) => t.index === Number(arg) - 1);
  if (turn === undefined) say(`No turn ${arg} here`, { error: true });
  return turn;
}

export function SessionCommands(props: SessionFeatureProps) {
  return props.session.project_id === QUESTIONS ? null : <WorkspaceCommands {...props} />;
}

function WorkspaceCommands(props: SessionFeatureProps) {
  const { view, session, scopes, serverCapabilities, call } = props;
  const [reverting, setReverting] = useState<Turn | null>(null);
  const turns = view.turns.map((t) => t.turn);
  const canPush = usePushCapable(props);
  const pushDialog = useStore(pushStore(session.id)).dialog;
  // The dialog belongs to this visit of the session: it does not come back by itself.
  useEffect(() => () => closePushDialog(session.id), [session.id]);
  const open = useOpenOutside();
  const lastAt = view.lastPush?.at ?? null;
  const idle = (say: Say): boolean => {
    if (view.runningTurn !== null) say("A turn is running", { error: true });
    else if (pushStore(session.id).getSnapshot().busy !== null) say("Still busy", { error: true });
    else return true;
    return false;
  };
  const failed = (say: Say) => {
    const notice = pushStore(session.id).getSnapshot().notice;
    say(notice?.kind === "error" ? notice.text : "Failed", { error: true });
  };

  useKeys(CHANGES_KEYS, {
    commands: {
      diff: {
        run: ({ argv, say }) => {
          const arg = argv[0];
          let index: number | null = null;
          if (arg !== undefined) {
            const turn = turnOf(arg, turns, say);
            if (turn === undefined) return;
            index = turn.index;
          }
          changesRequests.ask({ session: session.id, index });
          navigate(pathOf("s", session.id, "changes"));
        },
        complete: (argv) => (argv.length === 1 ? numbers(turns, withChanges(turns)) : []),
      },
      revert: {
        run: ({ argv, say }) => {
          if (!hasScope(scopes, "operate")) {
            say("Reverting needs the operate scope", { error: true });
            return;
          }
          if (!serverCapabilities.workspace.checkpoints) {
            say("No checkpoints for this project", { error: true });
            return;
          }
          const arg = argv[0];
          // Without a turn: the latest one there is to revert.
          const turn =
            arg !== undefined ? turnOf(arg, turns, say) : turns.filter(canRevertTo).at(-1);
          if (turn === undefined) {
            if (arg === undefined) say("Nothing to revert", { error: true });
            return;
          }
          if (!canRevertTo(turn)) {
            say(`Turn ${turn.index + 1} cannot be reverted to`, { error: true });
            return;
          }
          setReverting(turn);
        },
        complete: (argv) => (argv.length === 1 ? numbers(turns, canRevertTo) : []),
      },
      // Their outcome is shown by the Push control, where the changes are; here, in short.
      push: {
        when: () => canPush,
        run: ({ args, say }) => {
          if (args === "") {
            openPushDialog(session.id, "push");
            return;
          }
          if (!idle(say)) return;
          say("Pushing…");
          void push(call, session.id, lastAt, args).then((r) => {
            if (r === null) failed(say);
            else if (r.commit === undefined && !r.pushed) say("Nothing to push");
            else say(`Pushed ${r.branch}`);
          });
        },
      },
      pr: {
        when: () => canPush,
        run: ({ args, say }) => {
          if (args === "") {
            openPushDialog(session.id, "pull_request");
            return;
          }
          if (!idle(say)) return;
          say("Opening pull request…");
          void pullRequest(call, session.id, lastAt, open, { title: args }).then((url) => {
            if (url === null) failed(say);
            else say(`Pull request: ${url}`);
          });
        },
      },
    },
  });

  return (
    <>
      {reverting !== null ? (
        <RevertDialog
          turn={reverting}
          view={view}
          session={session}
          capabilities={props.capabilities}
          call={props.call}
          onClose={() => setReverting(null)}
        />
      ) : null}
      {pushDialog !== null && canPush ? (
        <PushDialog
          mode={pushDialog}
          view={view}
          session={session}
          call={call}
          onClose={() => closePushDialog(session.id)}
        />
      ) : null}
    </>
  );
}
