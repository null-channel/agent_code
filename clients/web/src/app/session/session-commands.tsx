// The session's commands from its menu and beyond (docs/keyboard.md 3.10): `:rename [title]`
// and `:archive` do what the menu's entries do; `:fork [turn]` and `:delete` are where the
// app gets the server's `session/fork` and `session/delete`. Deleting asks first, in a
// dialog whose focus starts on Cancel. Turns are numbered as people see them (`index + 1`).

import type { SessionView } from "@agentcode/client";
import type { Session, SessionId } from "@agentcode/protocol";
import { type ReactNode, useState } from "react";
import { actionErrorMessage } from "../../common/hooks/action";
import { defineKeys, useKeys, useKeysEnabled } from "../../common/hooks/keys";
import type { ConnectionInfo } from "../../extensions/types";
import { navigate, pathOf } from "../router";
import { ConfirmDialog } from "./ConfirmDialog";

export const SESSION_MENU_KEYS = defineKeys({
  section: "Session",
  commands: {
    rename: { args: "[title]", help: "Rename the session (without a title: the dialog)" },
    archive: "Archive the session",
    fork: { args: "[turn]", help: "A new session from this one, up to that turn" },
    delete: "Delete the session (asks first)",
  },
});

export interface SessionCommandsOptions {
  readonly session: Session;
  readonly view: SessionView | undefined;
  readonly info: ConnectionInfo | null;
  readonly openRename: () => void;
  readonly archive: () => void;
}

export function useSessionCommands(o: SessionCommandsOptions): ReactNode {
  const enabled = useKeysEnabled();
  const { session, info } = o;
  const [deleting, setDeleting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const canOperate = info?.scopes.includes("operate") === true;

  const remove = async () => {
    if (info === null || busy) return;
    setBusy(true);
    setError(null);
    try {
      await info.call("session/delete", { session_id: session.id });
      setDeleting(false);
      navigate(pathOf("p", session.project_id));
    } catch (err) {
      setError(actionErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  useKeys(
    SESSION_MENU_KEYS,
    {
      commands: {
        rename: async ({ args, say }) => {
          if (args === "") {
            o.openRename();
            return;
          }
          await info?.call("session/update", { session_id: session.id, title: args });
          say("Renamed");
        },
        archive: ({ say }) => {
          if (session.archived) say("The session is archived already");
          else o.archive();
        },
        fork: async ({ argv, say }) => {
          const caps = o.view?.capabilities ?? session.capabilities;
          if (!caps.fork) {
            say("This agent cannot fork a session", { error: true });
            return;
          }
          let turnId: string | undefined;
          if (argv[0] !== undefined) {
            const n = Number(argv[0]);
            const turn = o.view?.turns.find((t) => t.turn.index + 1 === n)?.turn;
            if (!Number.isInteger(n) || turn === undefined) {
              say(`No turn ${argv[0]} here`, { error: true });
              return;
            }
            turnId = turn.id;
          }
          const result = await info?.call("session/fork", {
            session_id: session.id,
            ...(turnId !== undefined ? { turn_id: turnId as never } : {}),
          });
          if (result === undefined) return;
          navigate(pathOf("s", result.session.id as SessionId));
          say("Forked into a new session");
        },
        delete: () => {
          setError(null);
          setDeleting(true);
        },
      },
    },
    { enabled: enabled && canOperate },
  );

  return (
    <ConfirmDialog
      open={deleting}
      title="Delete this session?"
      description="Its conversation goes, and its worktree if it has one. This cannot be undone."
      confirmLabel="Delete session"
      busyLabel="Deleting…"
      busy={busy}
      error={error}
      onCancel={() => setDeleting(false)}
      onConfirm={() => void remove()}
    />
  );
}
