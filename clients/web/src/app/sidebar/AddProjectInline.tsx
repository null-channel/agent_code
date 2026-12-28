// Adding a project from inside another form (the new-session dialog): the field and a
// button, with no dialog of its own. Where the server can create projects it is the one
// new-project field (a name, a repository or a path; `new-project.tsx`) with "Options";
// elsewhere a path, as before. It is not a <form>, because it sits inside one: Enter in the
// field adds the project instead of submitting the form around it (Enter on a highlighted
// suggestion takes the suggestion instead: the field handles that before it gets here).

import type { Project } from "@agentcode/protocol";
import type { KeyboardEvent } from "react";
import { Button } from "../../common/components/Button";
import { useConnectionInfo } from "../../common/hooks/app";
import { Disclosure, NewProjectField, useNewProject } from "./new-project";

export interface AddProjectInlineProps {
  /** No project exists yet: say what one is. */
  readonly first: boolean;
  /** The project the server made (or already had for that directory). */
  readonly onAdded: (project: Project) => void;
  /** Goes back to choosing among the existing projects. Absent when there are none. */
  readonly onBack?: () => void;
}

export function AddProjectInline({ first, onAdded, onBack }: AddProjectInlineProps) {
  const info = useConnectionInfo();
  const p = useNewProject();

  const add = async () => {
    const project = await p.submit();
    if (project !== null) onAdded(project);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter") return;
    e.preventDefault();
    void add();
  };

  return (
    <div className="flex flex-col gap-2" data-testid="add-project-inline">
      {p.oneField ? (
        <NewProjectField project={p} label="New project" onKeyDown={onKeyDown} />
      ) : (
        <NewProjectField
          project={p}
          label={first ? "Project directory" : "New project's directory"}
          hint={
            first
              ? "A session works in a project: a directory on the server's machine. Enter its full path, then add it."
              : "A directory on the server's machine: its full path."
          }
          onKeyDown={onKeyDown}
        />
      )}
      {p.repositoryControls}
      {p.oneField ? <Disclosure label="Options">{p.options}</Disclosure> : null}
      <div className="flex gap-2">
        <Button
          type="button"
          onClick={() => void add()}
          disabled={p.busy !== null || p.loadingOwners || info === null}
        >
          {p.busy ?? p.label}
        </Button>
        {onBack !== undefined ? (
          <Button type="button" variant="ghost" onClick={onBack}>
            Use an existing project
          </Button>
        ) : null}
      </div>
      {p.busy !== null ? (
        <p className="sr-only" role="status">
          {p.busy}
        </p>
      ) : null}
    </div>
  );
}
