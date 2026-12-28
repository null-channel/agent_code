// Adding a project. Where the server can create projects: one field (a name, a repository
// or a path; `new-project.tsx`) with the directory and the computer behind
// "Options". Elsewhere, as before: the path of a directory on the server's machine, absolute
// or from `~/`, with the directories there suggested while it is typed, and a name.

import type { FormEvent } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { TextField } from "../../common/components/Field";
import { useConnectionInfo } from "../../common/hooks/app";
import { Disclosure, NewProjectField, useNewProject } from "./new-project";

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
  const p = useNewProject();

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const project = await p.submit();
    if (project !== null) onClose();
  };

  const formId = "add-project-form";
  return (
    <Dialog
      open
      onClose={onClose}
      title={p.oneField ? "New project" : "Add a project"}
      {...(p.oneField ? {} : { description: "A directory on the server's machine." })}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            type="submit"
            form={formId}
            disabled={p.busy !== null || p.loadingOwners || info === null}
          >
            {p.busy ?? p.label}
          </Button>
        </>
      }
    >
      <form id={formId} className="flex flex-col gap-3" onSubmit={onSubmit}>
        <NewProjectField
          project={p}
          label={p.oneField ? "Name, repository or path" : "Path"}
          required
        />
        {p.repositoryControls}
        {p.oneField ? (
          <Disclosure label="Options">{p.options}</Disclosure>
        ) : (
          <TextField
            label="Name"
            placeholder="Optional; defaults to the directory's name"
            value={p.name}
            onChange={(e) => p.setName(e.target.value)}
          />
        )}
        {p.busy !== null ? (
          <p className="sr-only" role="status">
            {p.busy}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}
