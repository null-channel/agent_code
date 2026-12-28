// The one new-project field and what sits behind its "Options": shared by the add-project
// dialog and the add-project form inside the new-session dialog.
//
// The field takes a name (`project/create {name, repository}`), something `git clone` takes
// (`project/create {url}`) or a path (`project/add {root}`, with the directories there
// suggested), told apart by `readProjectInput`. A new folder gets Git by default. Where
// `gh` is available, the GitHub checkbox remembers its last setting (`create-repo.ts`).
// "Options" holds GitHub visibility, the parent directory and the computer. A clone or a
// new GitHub repository can take minutes: the call has no time limit, the button says what
// is under way, and the dialog around it can still be closed (the server finishes on its
// own).
//
// On a computer whose server cannot create projects the field takes only a path, exactly as
// before: `oneField` is false and the forms draw what they always drew.

import { isRpcError, machineById } from "@agentcode/client";
import type { MachineId, Project, RepositoryKind, ServerCapabilities } from "@agentcode/protocol";
import { type KeyboardEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { SelectField } from "../../common/components/Field";
import { PathField } from "../../common/components/PathField";
import { actionErrorMessage } from "../../common/hooks/action";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { Icon } from "../../common/icons/icons";
import { browserStorage, createRepoDefault, rememberCreateRepo } from "./create-repo";
import { useGithubOwner } from "./github-owner";
import { type ProjectInput, projectAction, readProjectInput } from "./project-input";

/** Who can see a new GitHub repository. */
type Visibility = "private" | "public";

/** The failure's text: the server's message, then what the program printed, when it says. */
export function newProjectError(error: unknown): string {
  const message = actionErrorMessage(error);
  const detail = isRpcError(error) ? error.data?.detail?.trim() : undefined;
  return detail ? `${message}\n${detail}` : message;
}

export interface NewProject {
  /** The computer's server can create projects: one field and its options. */
  readonly oneField: boolean;
  readonly text: string;
  readonly setText: (text: string) => void;
  readonly input: ProjectInput;
  /** The project's name, for `project/add` in the form of old (`oneField` false). */
  readonly name: string;
  readonly setName: (name: string) => void;
  readonly error: string | null;
  readonly setError: (error: string | null) => void;
  /** What is under way ("Cloning…"); null when nothing is. */
  readonly busy: string | null;
  readonly loadingOwners: boolean;
  /** What the button says. */
  readonly label: string;
  /** The computer the project goes on: null for this one. */
  readonly machineId: MachineId | null;
  /** Makes it; resolves with the project, or null after a failure (shown in `error`). */
  readonly submit: () => Promise<Project | null>;
  /** Git and GitHub choices, shown only for a new folder. */
  readonly repositoryControls: ReactNode;
  /** The options' controls. */
  readonly options: ReactNode;
}

/** The state and the calls of the new-project field. */
export function useNewProject(): NewProject {
  const info = useConnectionInfo();
  const view = useServerView();
  const [text, setTextState] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [chosenMachine, setMachine] = useState<MachineId | null>(null);
  const [choice, setChoice] = useState<RepositoryKind>(() =>
    createRepoDefault(browserStorage()) ? "github" : "local",
  );
  const [visibility, setVisibility] = useState<Visibility>("private");
  const [directory, setDirectory] = useState("");
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  // A computer that stopped being connected is no longer offered: back to this one.
  const machines = view.machines.filter((m) => m.status === "connected");
  const machineId =
    chosenMachine !== null && machines.some((m) => m.id === chosenMachine) ? chosenMachine : null;
  const local: ServerCapabilities | undefined = info?.server.capabilities;
  const caps =
    machineId === null ? local : (machineById(view, machineId)?.capabilities ?? undefined);
  const oneField = local?.projects?.create === true;
  const canCreate = caps?.projects?.create === true;
  const github = caps?.projects?.github === true;

  const repository = choice === "github" && !github ? "local" : choice;
  const input = readProjectInput(text, oneField && canCreate, repository);
  const action = projectAction(input);
  // What the repository controls are about: a new project, not a path or a clone.
  const fromName = oneField && canCreate && input.kind !== "path" && input.kind !== "url";

  const owner = useGithubOwner(fromName && repository === "github", machineId, busy !== null);

  const setRepository = (next: RepositoryKind) => {
    setError(null);
    setChoice(next);
    rememberCreateRepo(browserStorage(), next === "github");
  };

  const setText = (next: string) => {
    setTextState(next);
    setError(null);
  };

  const submit = async (): Promise<Project | null> => {
    if (info === null || busy !== null || owner.loading) return null;
    const on = machineId !== null ? { machine_id: machineId } : {};
    const dir = directory.trim();
    let run: () => Promise<{ project: Project }>;
    switch (input.kind) {
      case "empty":
        setError(
          oneField ? "Enter a name, a repository or a path." : "Enter the project's directory.",
        );
        return null;
      case "invalid":
        setError(input.message);
        return null;
      case "path": {
        const n = oneField ? "" : name.trim();
        run = () =>
          info.call("project/add", { root: input.path, ...(n ? { name: n } : {}), ...on });
        break;
      }
      case "url":
        run = () =>
          info.call(
            "project/create",
            { url: input.url, ...(dir ? { directory: dir } : {}), ...on },
            { timeoutMs: 0 },
          );
        break;
      case "name":
        run = () =>
          info.call(
            "project/create",
            {
              name: input.name,
              repository,
              ...(owner.organization ? { github_owner: owner.organization } : {}),
              ...(repository === "github" && visibility === "public" ? { visibility } : {}),
              ...(dir ? { directory: dir } : {}),
              ...on,
            },
            { timeoutMs: 0 },
          );
        break;
    }
    setBusy(action.busy);
    setError(null);
    try {
      const { project } = await run();
      return live.current ? project : null;
    } catch (e) {
      if (live.current) setError(newProjectError(e));
      return null;
    } finally {
      if (live.current) setBusy(null);
    }
  };

  const repositoryControls = fromName ? (
    <div className="flex flex-col gap-2">
      <label className="inline-flex items-center gap-1.5 self-start text-sm">
        <input
          type="checkbox"
          checked={repository !== "none"}
          disabled={busy !== null}
          onChange={(e) => setRepository(e.target.checked ? "local" : "none")}
        />
        Initialize Git repository
      </label>
      {repository === "none" ? (
        <p className="text-xs text-muted">
          Sessions work directly in this folder without Git checkpoints or worktrees.
        </p>
      ) : github ? (
        <label className="inline-flex items-center gap-1.5 self-start text-sm">
          <input
            type="checkbox"
            checked={repository === "github"}
            disabled={busy !== null}
            onChange={(e) => setRepository(e.target.checked ? "github" : "local")}
            data-testid="new-project-create-repo"
          />
          Create GitHub repository
        </label>
      ) : null}
      {owner.field}
    </div>
  ) : null;

  const options = (
    <NewProjectOptions
      visibility={fromName && repository === "github" ? visibility : null}
      onVisibility={setVisibility}
      directory={directory}
      onDirectory={setDirectory}
      machines={view.machines.length > 0 ? machines : null}
      here={info?.server.server.name ?? "This computer"}
      machineId={machineId}
      onMachine={(id) => {
        setError(null);
        setMachine(id);
      }}
    />
  );

  return {
    oneField,
    text,
    setText,
    input,
    name,
    setName,
    error,
    setError,
    busy,
    loadingOwners: owner.loading,
    label: action.label,
    machineId,
    submit,
    repositoryControls,
    options,
  };
}

function NewProjectOptions({
  visibility,
  onVisibility,
  directory,
  onDirectory,
  machines,
  here,
  machineId,
  onMachine,
}: {
  readonly visibility: Visibility | null;
  readonly onVisibility: (v: Visibility) => void;
  readonly directory: string;
  readonly onDirectory: (dir: string) => void;
  /** The connected computers; null when the server connects to none. */
  readonly machines: readonly { readonly id: MachineId; readonly name: string }[] | null;
  /** This computer's name: the server's, as "Run on" shows it. */
  readonly here: string;
  readonly machineId: MachineId | null;
  readonly onMachine: (id: MachineId | null) => void;
}) {
  return (
    <div className="flex flex-col gap-3" data-testid="new-project-options">
      {machines !== null ? (
        <SelectField
          label="Computer"
          value={machineId ?? ""}
          onChange={(e) => onMachine(e.target.value === "" ? null : (e.target.value as MachineId))}
        >
          <option value="">{here}</option>
          {machines.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name}
            </option>
          ))}
        </SelectField>
      ) : null}
      {visibility !== null ? (
        <SelectField
          label="Visibility"
          value={visibility}
          onChange={(e) => onVisibility(e.target.value as Visibility)}
        >
          <option value="private">Private</option>
          <option value="public">Public</option>
        </SelectField>
      ) : null}
      <PathField
        label="Directory"
        placeholder="Default"
        value={directory}
        onValueChange={onDirectory}
        machineId={machineId}
      />
    </div>
  );
}

/** A disclosure: the button that shows or hides what follows it. */
export function Disclosure({
  label,
  children,
}: {
  readonly label: string;
  readonly children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <div className="flex flex-col gap-3">
      <button
        type="button"
        className="inline-flex items-center gap-1 self-start text-sm text-muted hover:text-fg"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(!open)}
      >
        <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
        {label}
      </button>
      <div id={id} hidden={!open}>
        {open ? children : null}
      </div>
    </div>
  );
}

/** The one field: a name, a repository or a path, with directory suggestions for a path. */
export function NewProjectField({
  project,
  label,
  hint,
  onKeyDown,
  required,
}: {
  readonly project: NewProject;
  readonly label: string;
  readonly hint?: ReactNode;
  readonly onKeyDown?: (e: KeyboardEvent<HTMLInputElement>) => void;
  readonly required?: boolean;
}) {
  const p = project;
  return (
    <PathField
      label={label}
      required={required}
      {...(hint !== undefined ? { hint } : {})}
      placeholder={p.oneField ? "my-app" : "/home/me/code/app"}
      value={p.text}
      onValueChange={p.setText}
      suggest={!p.oneField || p.input.kind === "path"}
      machineId={p.machineId}
      error={p.error}
      data-testid="new-project-field"
      data-kind={p.input.kind}
      {...(onKeyDown !== undefined ? { onKeyDown } : {})}
    />
  );
}
