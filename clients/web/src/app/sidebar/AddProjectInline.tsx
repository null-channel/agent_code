// Adding a project from inside another form (the new-session dialog): a path and a button,
// with no dialog of its own. It is not a <form>, because it sits inside one: Enter in the
// path adds the project instead of submitting the form around it (Enter on a highlighted
// suggestion takes the suggestion instead: the field handles that before it gets here).

import type { Project } from "@agentcode/protocol";
import { type KeyboardEvent, useState } from "react";
import { Button } from "../../common/components/Button";
import { PathField } from "../../common/components/PathField";
import { useConnectionInfo } from "../../common/hooks/app";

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
  const [root, setRoot] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const add = async () => {
    if (info === null || busy) return;
    const path = root.trim();
    if (path === "") {
      setError("Enter the project's directory.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const { project } = await info.call("project/add", { root: path });
      onAdded(project);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter") return;
    e.preventDefault();
    void add();
  };

  return (
    <div className="flex flex-col gap-2" data-testid="add-project-inline">
      <PathField
        label={first ? "Project directory" : "New project's directory"}
        hint={
          first
            ? "A session works in a project: a directory on the server's machine. Enter its full path, then add it."
            : "A directory on the server's machine: its full path."
        }
        placeholder="/home/me/code/app"
        value={root}
        onValueChange={(next) => {
          setRoot(next);
          setError(null);
        }}
        onKeyDown={onKeyDown}
        error={error}
      />
      <div className="flex gap-2">
        <Button type="button" onClick={() => void add()} disabled={busy || info === null}>
          {busy ? "Adding…" : "Add project"}
        </Button>
        {onBack !== undefined ? (
          <Button type="button" variant="ghost" onClick={onBack}>
            Use an existing project
          </Button>
        ) : null}
      </div>
    </div>
  );
}
