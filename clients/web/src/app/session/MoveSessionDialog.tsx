import { groupOfProject, projectMachine, sessionMachine } from "@agentcode/client";
import type { SessionSummary } from "@agentcode/protocol";
import { useId, useState } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { SelectField } from "../../common/components/Field";
import type { MenuItem } from "../../common/components/Menu";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { QUESTIONS } from "../../common/questions";
import { useFold } from "../sidebar/folds";

// Shared by the session header and sidebar. Chat folders are separate, and
// the local server cannot move a conversation on a relayed computer.
export function useMoveSession(session: SessionSummary) {
  const view = useServerView();
  const [open, setOpen] = useState(false);
  const items: MenuItem[] = [];
  if (session.project_id !== QUESTIONS && sessionMachine(view, session) === null) {
    items.push({
      id: "move-project",
      label: "Move to project…",
      icon: "move",
      disabled: session.status !== "idle",
      onSelect: () => setOpen(true),
    });
  }
  return {
    items,
    dialog: open && <MoveSessionDialog session={session} close={() => setOpen(false)} />,
  };
}

function MoveSessionDialog({ session, close }: { session: SessionSummary; close: () => void }) {
  const info = useConnectionInfo();
  const view = useServerView();
  const action = useAction();
  const form = useId();
  const [from] = useState(session.project_id);
  const [target, setTarget] = useState("");
  const projects = view.projects.filter(
    (p) => p.id !== from && p.id !== QUESTIONS && !p.archived && projectMachine(p) === null,
  );
  const destination = projects.find((p) => p.id === target);
  const group = destination && groupOfProject(view, destination.id);
  const fold = useFold(info?.server.server.id ?? null, group?.primary.project.id ?? target);
  const worktree = session.workspace.mode === "worktree";
  const disabled =
    action.busy ||
    !destination ||
    !info ||
    session.status !== "idle" ||
    session.project_id !== from;

  async function submit() {
    if (disabled || !info || !destination) return;
    // CONTRACT: session/move is a server extension until protocol generation includes it.
    const ok = await action.run(() =>
      info.client.callRaw("session/move", {
        session_id: session.id,
        from_project_id: from,
        project_id: destination.id,
      }),
    );
    if (ok) {
      fold.setCollapsed(false);
      close();
    }
  }

  return (
    <Dialog
      open
      title="Move session"
      description={session.title ?? "Untitled session"}
      onClose={() => {
        if (!action.busy) close();
      }}
      footer={
        <>
          <Button onClick={close} disabled={action.busy}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form={form} disabled={disabled}>
            {action.busy ? "Moving…" : "Move"}
          </Button>
        </>
      }
    >
      <form
        id={form}
        className="flex flex-col gap-3 text-sm"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {projects.length === 0 ? (
          <p>Add or unarchive another project on this computer to move this session.</p>
        ) : (
          <>
            <SelectField
              label="Destination project"
              value={target}
              disabled={action.busy}
              onChange={(e) => {
                setTarget(e.target.value);
                action.clear();
              }}
            >
              <option value="" disabled>
                Choose a project…
              </option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name} · {p.root}
                </option>
              ))}
            </SelectField>
            <p>
              The conversation moves with its history. Files and branches stay where they are.
              Previous checkpoints will no longer be available for review or revert.
            </p>
            {destination && (
              <p className="text-muted">
                {worktree && destination.git
                  ? `Work will continue in a new worktree of ${destination.name}.`
                  : `Work will continue directly in ${destination.root}.`}{" "}
                Auto-push turns off. Review agent permissions before continuing.
              </p>
            )}
          </>
        )}
        {session.project_id !== from ? (
          <p role="alert">This session has already moved.</p>
        ) : session.status !== "idle" ? (
          <p role="status">Wait for the session to become idle.</p>
        ) : (
          action.error && (
            <p role="alert" className="text-danger">
              {action.error}
            </p>
          )
        )}
      </form>
    </Dialog>
  );
}
