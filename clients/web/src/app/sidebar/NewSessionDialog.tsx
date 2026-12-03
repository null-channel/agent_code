// Starting a session: a project, an agent and, where the server and project support it, a
// git worktree. Agents known not to work (not installed, not signed in) are listed but
// disabled, with the reason. An agent not checked yet, or whose check failed, can still be
// chosen: the server does not refuse it, and with `--no-probe` (or while the first checks
// run) every agent is unchecked.

import type { AgentInfo, ProjectId, SessionCreateParams } from "@agentcode/protocol";
import { type FormEvent, useState } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { SelectField, TextField } from "../../common/components/Field";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { navigate, pathOf } from "../router";

export interface NewSessionDialogProps {
  readonly open: boolean;
  readonly onClose: () => void;
  /** The project to preselect. */
  readonly projectId?: ProjectId | null;
}

const AVAILABILITY: Readonly<Record<string, string>> = {
  not_installed: "not installed",
  unauthenticated: "not signed in",
  error: "failed its check",
  unknown: "not checked yet",
};

/** A note shown after the agent's name, or null when it is available. */
function availabilityNote(agent: AgentInfo): string | null {
  if (agent.availability === "available") return null;
  return AVAILABILITY[agent.availability] ?? agent.availability;
}

/** Whether the agent can be chosen: everything except a known failure to start it. */
function selectable(agent: AgentInfo): boolean {
  return agent.availability !== "not_installed" && agent.availability !== "unauthenticated";
}

export function NewSessionDialog({ open, onClose, projectId }: NewSessionDialogProps) {
  if (!open) return null;
  return <NewSessionForm onClose={onClose} projectId={projectId ?? null} />;
}

function NewSessionForm({ onClose, projectId }: { onClose: () => void; projectId: string | null }) {
  const view = useServerView();
  const info = useConnectionInfo();
  // The choices start empty and fall back to a default until the person picks one, so a
  // list that arrives after the dialog opened (or changes meanwhile) is still used.
  const [projectChoice, setProject] = useState<string>(projectId ?? "");
  const [agentChoice, setAgent] = useState<string>("");
  const project = view.projects.some((p) => p.id === projectChoice)
    ? projectChoice
    : (view.projects[0]?.id ?? "");
  const usable = view.agents.filter(selectable);
  const agent = usable.some((a) => a.id === agentChoice)
    ? agentChoice
    : ((usable.find((a) => a.availability === "available") ?? usable[0])?.id ?? "");
  const [title, setTitle] = useState("");
  const [worktree, setWorktree] = useState(false);
  const [branch, setBranch] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const chosenProject = view.projects.find((p) => p.id === project);
  const canWorktree =
    info?.server.capabilities.workspace.worktrees === true && chosenProject?.git === true;
  const canOperate = info?.scopes.includes("operate") ?? false;

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (info === null) return;
    if (project === "" || agent === "") {
      setError("Choose a project and an agent.");
      return;
    }
    const params: SessionCreateParams = {
      project_id: project as ProjectId,
      agent_id: agent,
    };
    if (title.trim() !== "") params.title = title.trim();
    if (canWorktree && worktree) {
      params.workspace = { mode: "worktree", ...(branch.trim() ? { branch: branch.trim() } : {}) };
    }
    setBusy(true);
    setError(null);
    try {
      const { session } = await info.call("session/create", params);
      onClose();
      navigate(pathOf("s", session.id));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const formId = "new-session-form";
  return (
    <Dialog
      open
      onClose={onClose}
      title="New session"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            type="submit"
            form={formId}
            disabled={busy || info === null || !canOperate}
          >
            {busy ? "Starting…" : "Start session"}
          </Button>
        </>
      }
    >
      <form id={formId} className="flex flex-col gap-3" onSubmit={onSubmit}>
        {view.projects.length === 0 ? (
          <p className="text-sm text-muted">Add a project first.</p>
        ) : (
          <SelectField
            label="Project"
            value={project}
            onChange={(e) => {
              setProject(e.target.value);
              setWorktree(false);
            }}
          >
            {view.projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name} ({p.root})
              </option>
            ))}
          </SelectField>
        )}
        <SelectField label="Agent" value={agent} onChange={(e) => setAgent(e.target.value)}>
          {view.agents.length === 0 ? <option value="">No agents configured</option> : null}
          {view.agents.map((a) => {
            const reason = availabilityNote(a);
            return (
              <option key={a.id} value={a.id} disabled={!selectable(a)}>
                {a.name}
                {reason !== null ? ` (${reason})` : ""}
              </option>
            );
          })}
        </SelectField>
        <TextField
          label="Title"
          placeholder="Optional"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
        />
        {canWorktree ? (
          <div className="flex flex-col gap-2">
            <label className="inline-flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                checked={worktree}
                onChange={(e) => setWorktree(e.target.checked)}
              />
              Work in a new git worktree
            </label>
            {worktree ? (
              <TextField
                label="Branch"
                placeholder="Optional; the server names it otherwise"
                value={branch}
                onChange={(e) => setBranch(e.target.value)}
                spellCheck={false}
              />
            ) : null}
          </div>
        ) : null}
        {!canOperate && info !== null ? (
          <p className="text-sm text-muted">
            This connection cannot start sessions (no operate scope).
          </p>
        ) : null}
        {error !== null ? (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}
