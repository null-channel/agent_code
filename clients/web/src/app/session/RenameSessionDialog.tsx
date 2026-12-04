// Renaming a session: its title in a text field. Enter saves, Escape cancels; an empty title
// is not accepted. A failure shows in the dialog and keeps what was typed. A title a person
// sets is never replaced by a generated one (docs/sessions-and-projects.md, section 2).

import type { SessionId } from "@agentcode/protocol";
import { type FormEvent, useState } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { TextField } from "../../common/components/Field";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";

export interface RenameSessionDialogProps {
  readonly open: boolean;
  readonly onClose: () => void;
  readonly sessionId: string;
  /** The title now, absent when the session has none. */
  readonly title: string | undefined;
}

export function RenameSessionDialog({ open, ...rest }: RenameSessionDialogProps) {
  if (!open) return null;
  return <RenameForm {...rest} />;
}

function RenameForm({ onClose, sessionId, title }: Omit<RenameSessionDialogProps, "open">) {
  const info = useConnectionInfo();
  const [text, setText] = useState(title ?? "");
  const [empty, setEmpty] = useState(false);
  const save = useAction();
  const formId = `rename-${sessionId}`;

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (info === null || save.busy) return;
    const next = text.trim();
    if (next === "") {
      setEmpty(true);
      return;
    }
    const ok = await save.run(() =>
      info.call("session/update", { session_id: sessionId as SessionId, title: next }),
    );
    if (ok) onClose();
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Rename session"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit" form={formId} disabled={save.busy}>
            {save.busy ? "Saving…" : "Save"}
          </Button>
        </>
      }
    >
      <form id={formId} className="flex flex-col gap-3" onSubmit={onSubmit}>
        <TextField
          label="Title"
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setEmpty(false);
          }}
          onFocus={(e) => e.currentTarget.select()}
          error={empty ? "Enter a title." : null}
          spellCheck
        />
        {save.error !== null ? (
          <p role="alert" className="text-sm text-danger">
            {save.error}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}
