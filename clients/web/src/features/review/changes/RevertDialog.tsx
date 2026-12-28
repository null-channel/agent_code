// Revert to before a chosen turn: shows which files will change (the diff from before that
// turn to now) and whether the conversation is rewound too, which follows the agent's
// `rewind` capability: files only when it cannot rewind. Asks, calls `workspace/revert`,
// and shows the result.

import type { SessionView } from "@agentcode/client";
import type {
  Capabilities,
  Session,
  Turn,
  WorkspaceRevertParams,
  WorkspaceRevertResult,
} from "@agentcode/protocol";
import { useState } from "react";
import { Button, Dialog, hasCapability, ScrollArea } from "../../../common";
import type { Call } from "../../../extensions/types";
import { ChangeBadge, LineCounts } from "../diff/DiffView";
import { touchWorkspace } from "../push/state";
import { useLoad } from "../shared/load";
import { ErrorLine, LoadState } from "../shared/ui";
import { reviewDiff } from "./Comparison";
import { changesKey, namesOf, turnName, turnRange, turnsUndoneBy } from "./turns";

type Phase =
  | { readonly state: "asking" }
  | { readonly state: "running" }
  | { readonly state: "done"; readonly result: WorkspaceRevertResult }
  | { readonly state: "error"; readonly error: unknown };

/** True when reverting rewinds the conversation too (the agent's `rewind` is not `none`). */
export function rewindsConversation(caps: Capabilities): boolean {
  return hasCapability(caps, "rewind");
}

export function RevertDialog({
  turn,
  view,
  session,
  capabilities,
  call,
  onClose,
}: {
  readonly turn: Turn;
  readonly view: SessionView;
  readonly session: Session;
  readonly capabilities: Capabilities;
  readonly call: Call;
  readonly onClose: () => void;
}) {
  const [phase, setPhase] = useState<Phase>({ state: "asking" });
  const rewinds = rewindsConversation(capabilities);
  const undone = turnsUndoneBy(view, turn);
  const range = turnRange(undone);
  const running = view.runningTurn !== null;

  // Revert always restores the checkpoint, even when review is showing a merge base.
  const [preview, retry] = useLoad(
    phase.state === "done" ? null : `${session.id}:${turn.id}:${changesKey(view)}`,
    () => reviewDiff(call, { session_id: session.id, from: turn.id }, "workspace"),
  );
  const checkout = preview.state === "ok" ? preview.value.branch_switch : undefined;

  const revert = () => {
    setPhase({ state: "running" });
    const params: WorkspaceRevertParams = { session_id: session.id, to_turn: turn.id };
    if (!rewinds) params.files_only = true;
    call("workspace/revert", params).then(
      (result) => {
        touchWorkspace(session.id);
        setPhase({ state: "done", result });
      },
      (error: unknown) => setPhase({ state: "error", error }),
    );
  };

  const title = `Revert to before ${turnName(turn).toLowerCase()}`;
  const files = preview.state === "ok" ? preview.value.files : null;

  if (phase.state === "done") {
    const r = phase.result;
    return (
      <Dialog
        open
        onClose={onClose}
        title="Reverted"
        footer={
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        }
      >
        <div role="status" className="flex flex-col gap-2 text-sm">
          <p>
            {r.files.length === 0
              ? "No files needed restoring."
              : `Restored ${r.files.length === 1 ? "1 file" : `${r.files.length} files`}:`}
          </p>
          {r.files.length > 0 ? (
            <ul aria-label="Restored files" className="list-disc pl-5 font-mono text-xs">
              {r.files.map((f) => (
                <li key={f}>{f}</li>
              ))}
            </ul>
          ) : null}
          <p>
            {r.conversation_rewound
              ? `The conversation was rewound: ${namesOf(view, r.rewound_turn_ids).join(", ") || "no turns"} undone. ${r.rewound_turn_ids.length === 1 ? "It stays in the history, and its usage stays counted." : "They stay in the history, and their usage stays counted."}`
              : "The conversation was not rewound. The agent is told at the start of the next turn that the files were reverted."}
          </p>
        </div>
      </Dialog>
    );
  }

  // While the revert runs the dialog stays open, so its result or error is not lost.
  const close = phase.state === "running" ? () => {} : onClose;

  return (
    <Dialog
      open
      onClose={close}
      title={title}
      description={`Restores the files as they were before ${turnName(turn).toLowerCase()}.`}
      footer={
        <>
          <Button onClick={close} disabled={phase.state === "running"}>
            Cancel
          </Button>
          <Button
            variant="danger"
            disabled={phase.state === "running" || running || files === null}
            onClick={revert}
          >
            {rewinds ? "Revert files and conversation" : "Revert files only"}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm">
        <section aria-label="Files that will change" className="flex flex-col gap-1">
          <h3 className="font-medium">Files that will change</h3>
          <LoadState loaded={preview} what="the files" />
          {preview.state === "error" && <Button onClick={retry}>Retry preview</Button>}
          {checkout && files && (
            <p role="alert" className="rounded border border-warn p-2 text-warn break-words">
              <strong>This revert crosses a branch switch.</strong> The checkpoint was taken on{" "}
              <code>{checkout.from}</code>. The checkout stays on <code>{checkout.to}</code>.
              Reverting restores the full checkpoint, including differences from switching branches.{" "}
              {files.length === 1 ? "1 file" : `${files.length} files`} will change.
            </p>
          )}
          {files !== null && files.length === 0 ? (
            <p className="text-muted">No files differ from before this turn.</p>
          ) : null}
          {files !== null && files.length > 0 ? (
            <ScrollArea label="Files that will change" className="max-h-48 overflow-y-auto">
              <ul className="flex flex-col gap-1">
                {files.map((f) => (
                  <li key={`${f.old_path ?? ""}>${f.path}`} className="flex items-center gap-2">
                    <ChangeBadge change={f.change} />
                    <span className="min-w-0 flex-1 truncate font-mono text-xs">{f.path}</span>
                    {f.binary ? (
                      <span className="text-xs text-muted">binary</span>
                    ) : (
                      <LineCounts added={f.added} removed={f.removed} />
                    )}
                  </li>
                ))}
              </ul>
            </ScrollArea>
          ) : null}
        </section>
        <section aria-label="Conversation" className="flex flex-col gap-1">
          <h3 className="font-medium">Conversation</h3>
          {rewinds ? (
            <p data-rewind="conversation">
              The conversation is rewound too: {range} will be undone and the agent will no longer
              see {undone.length === 1 ? "it" : "them"}. Undone turns stay in the history, and their
              usage stays counted.
            </p>
          ) : (
            <p data-rewind="files_only">
              Files only: this agent cannot rewind its conversation, so it keeps {range} in its
              memory and is told at the start of the next turn that the files were reverted.
            </p>
          )}
        </section>
        {running ? (
          <p className="text-warn">A turn is running. Wait for it to finish before reverting.</p>
        ) : null}
        {phase.state === "running" ? (
          <p role="status" className="text-muted">
            Reverting…
          </p>
        ) : null}
        {phase.state === "error" ? <ErrorLine error={phase.error} /> : null}
      </div>
    </Dialog>
  );
}
