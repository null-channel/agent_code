// Adding a project: the path of a directory on the server's machine, absolute or from `~/`,
// with the directories there suggested while it is typed.

import { type FormEvent, useState } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { TextField } from "../../common/components/Field";
import { PathField } from "../../common/components/PathField";
import { useConnectionInfo } from "../../common/hooks/app";

export function AddProjectDialog({
  open,
  onClose,
}: {
  readonly open: boolean;
  readonly onClose: () => void;
}) {
  if (!open) return null;
  return <AddProjectForm onClose={onClose} />;
}

function AddProjectForm({ onClose }: { onClose: () => void }) {
  const info = useConnectionInfo();
  const [root, setRoot] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (info === null) return;
    const path = root.trim();
    if (path === "") {
      setError("Enter the project's directory.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await info.call("project/add", { root: path, ...(name.trim() ? { name: name.trim() } : {}) });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const formId = "add-project-form";
  return (
    <Dialog
      open
      onClose={onClose}
      title="Add a project"
      description="A directory on the server's machine."
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit" form={formId} disabled={busy || info === null}>
            {busy ? "Adding…" : "Add project"}
          </Button>
        </>
      }
    >
      <form id={formId} className="flex flex-col gap-3" onSubmit={onSubmit}>
        <PathField
          label="Path"
          placeholder="/home/me/code/app"
          value={root}
          onValueChange={setRoot}
          error={error}
          required
        />
        <TextField
          label="Name"
          placeholder="Optional; defaults to the directory's name"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </form>
    </Dialog>
  );
}
