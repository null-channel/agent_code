// Starting a session: a project, an agent and, where the server and project support it, a
// git worktree. With no project yet, or on request, the project is added right here by its
// directory. Agents known not to work (not installed, not signed in) are listed but
// disabled, with the reason and what the server says to do about it. An agent not checked
// yet, or whose check failed, can still be chosen: the server does not refuse it, and with
// `--no-probe` (or while the first checks run) every agent is unchecked.
//
// The agents are listed as the chosen project sees them (`agent/list` with its id): a
// trusted project's own agents are included, in place of agents with the same id, and every
// agent carries a badge saying where it comes from. A project with configuration of its own
// that is not trusted gets a one-line banner with the trust dialog; a session refused
// because the project is not trusted says so and offers the same.

import type { AgentInfo, Project, ProjectId, SessionCreateParams } from "@agentcode/protocol";
import { type FormEvent, useEffect, useId, useMemo, useState } from "react";
import { Button } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { Dialog } from "../../common/components/Dialog";
import { SelectField, TextField } from "../../common/components/Field";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { own } from "../../common/lookup";
import { Revealed } from "../../common/text/Revealed";
import { useProjectAgents } from "../../common/trust/agents";
import { OriginBadge, TrustBanner, TrustRefusal } from "../../common/trust/TrustBanner";
import { errorMessage, isTrustRefusalFor } from "../../common/trust/trust";
import { navigate, pathOf } from "../router";
import { AddProjectInline } from "./AddProjectInline";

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
  return own(AVAILABILITY, agent.availability) ?? agent.availability;
}

/** Whether the agent can be chosen: everything except a known failure to start it. */
function selectable(agent: AgentInfo): boolean {
  return agent.availability !== "not_installed" && agent.availability !== "unauthenticated";
}

export function NewSessionDialog({ open, onClose, projectId }: NewSessionDialogProps) {
  if (!open) return null;
  return <NewSessionForm onClose={onClose} projectId={projectId ?? null} />;
}

/** Why session/create failed: a plain message, or the project's trust. */
type CreateError = { readonly text: string; readonly trust: boolean };

function NewSessionForm({ onClose, projectId }: { onClose: () => void; projectId: string | null }) {
  const view = useServerView();
  const info = useConnectionInfo();
  // The choices start empty and fall back to a default until the person picks one, so a
  // list that arrives after the dialog opened (or changes meanwhile) is still used.
  const [projectChoice, setProject] = useState<string>(projectId ?? "");
  const [agentChoice, setAgent] = useState<string>("");
  // A project added here counts at once: the server's event for it may come a moment after
  // the answer. Once the server's list has it, the list alone is followed again.
  const [added, setAdded] = useState<Project | null>(null);
  const [adding, setAdding] = useState(false);
  // Archived projects are not offered. Adding the directory of an archived project brings it
  // back: it counts as added until the server's list has it unarchived.
  const offered = useMemo(() => view.projects.filter((p) => p.archived !== true), [view.projects]);
  const listed = added !== null && offered.some((p) => p.id === added.id);
  useEffect(() => {
    if (listed) setAdded(null);
  }, [listed]);
  const projects = added !== null && !listed ? [...offered, added] : offered;
  const project = projects.some((p) => p.id === projectChoice)
    ? projectChoice
    : (projects[0]?.id ?? "");
  const projectAgents = useProjectAgents(project === "" ? null : project);
  // Until the project's own list arrives, the server-wide list.
  const agents = projectAgents.agents ?? view.agents;
  const usable = agents.filter(selectable);
  const agent = usable.some((a) => a.id === agentChoice)
    ? agentChoice
    : ((usable.find((a) => a.availability === "available") ?? usable[0])?.id ?? "");
  const [title, setTitle] = useState("");
  const [worktree, setWorktree] = useState(false);
  const [branch, setBranch] = useState("");
  const [error, setError] = useState<CreateError | null>(null);
  const [busy, setBusy] = useState(false);

  const chosenProject = projects.find((p) => p.id === project);
  const canWorktree =
    info?.server.capabilities.workspace.worktrees === true && chosenProject?.git === true;
  const canOperate = info?.scopes.includes("operate") ?? false;
  // A refusal for lack of trust is over once the project is trusted.
  const chosenTrusted = chosenProject?.trusted === true;
  useEffect(() => {
    if (chosenTrusted) setError((e) => (e?.trust === true ? null : e));
  }, [chosenTrusted]);

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (info === null) return;
    if (project === "") {
      setError({ text: "Add a project first: enter its directory above.", trust: false });
      return;
    }
    // The chosen project is not on screen while another is being added: starting would
    // start in a project the person cannot see, not in the directory they are typing.
    if (adding) {
      setError({ text: "Add the project first, or go back to an existing one.", trust: false });
      return;
    }
    if (agent === "") {
      setError({ text: "None of the agents can be started.", trust: false });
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
      const trust = await isTrustRefusalFor(info.call, err, chosenProject, agent);
      setError({ text: errorMessage(err), trust });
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
            disabled={
              busy || info === null || !canOperate || project === "" || agent === "" || adding
            }
          >
            {busy ? "Starting…" : "Start session"}
          </Button>
        </>
      }
    >
      <form id={formId} className="flex flex-col gap-3" onSubmit={onSubmit}>
        {projects.length === 0 || adding ? (
          <AddProjectInline
            first={projects.length === 0}
            onAdded={(p) => {
              setAdded(p);
              setProject(p.id);
              setAdding(false);
              setWorktree(false);
              setError(null);
            }}
            {...(projects.length === 0 ? {} : { onBack: () => setAdding(false) })}
          />
        ) : (
          <div className="flex flex-col gap-1">
            <SelectField
              label="Project"
              value={project}
              onChange={(e) => {
                setProject(e.target.value);
                setWorktree(false);
                setError(null);
              }}
            >
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name} ({p.root})
                </option>
              ))}
            </SelectField>
            <button
              type="button"
              className="self-start text-xs text-muted underline hover:text-fg"
              onClick={() => setAdding(true)}
            >
              Add another project…
            </button>
          </div>
        )}
        {/* Not while another project is being added: "this project" would be one not shown. */}
        <TrustBanner projectId={adding ? "" : project} className="-mx-1 rounded-md border" />
        <AgentChoice agents={agents} value={agent} onChange={setAgent} />
        {agents.length > 0 && usable.length === 0 ? (
          <p className="text-sm text-muted" data-testid="no-usable-agent">
            None of these agents can be started on this server yet; each one says why.
          </p>
        ) : null}
        {projectAgents.error !== null ? (
          <p className="text-xs text-muted">
            This project's agents could not be listed ({projectAgents.error}); showing the server's.
          </p>
        ) : null}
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
        {error?.trust && chosenProject !== undefined ? (
          <TrustRefusal
            project={chosenProject}
            what="The session was not started"
            message={error.text}
          />
        ) : error !== null ? (
          <p role="alert" className="text-sm text-danger">
            {error.text}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}

/** The agents as radio buttons: name drawn exactly, where it comes from, and availability. */
function AgentChoice({
  agents,
  value,
  onChange,
}: {
  readonly agents: readonly AgentInfo[];
  readonly value: string;
  readonly onChange: (id: string) => void;
}) {
  const base = useId();
  return (
    <fieldset className="flex flex-col gap-1">
      <legend className="mb-1 text-sm font-medium">Agent</legend>
      {agents.length === 0 ? <p className="text-sm text-muted">No agents configured.</p> : null}
      <ul className="flex max-h-60 flex-col gap-0.5 overflow-y-auto rounded-md border border-line p-1">
        {agents.map((a, i) => {
          const reason = availabilityNote(a);
          const disabled = !selectable(a);
          // What the server's check said, for an agent that is not simply available: what
          // is missing and what to do about it.
          const why = reason !== null ? (a.probe?.message ?? null) : null;
          // By place in the list, not by the agent's id: an id may hold spaces, which
          // would make it several references.
          const whyId = `${base}-why-${i}`;
          return (
            <li key={a.id}>
              <label
                className={cx(
                  "flex items-center gap-2 rounded px-2 py-1 text-sm",
                  disabled ? "opacity-60" : "cursor-pointer hover:bg-raised",
                  a.id === value && "bg-raised",
                )}
                data-agent-id={a.id}
              >
                <input
                  type="radio"
                  name="agent"
                  value={a.id}
                  checked={a.id === value}
                  disabled={disabled}
                  aria-describedby={why !== null ? whyId : undefined}
                  onChange={() => onChange(a.id)}
                />
                <span className="min-w-0 flex-1 break-words">
                  <Revealed exact breaks text={a.name} />
                  {reason !== null ? <span className="text-muted"> ({reason})</span> : null}
                </span>
                <OriginBadge origin={a.origin} />
              </label>
              {why !== null ? (
                <p
                  id={whyId}
                  className="break-words px-2 pb-1 pl-8 text-xs text-muted"
                  data-agent-why={a.id}
                >
                  <Revealed text={why} />
                </p>
              ) : null}
            </li>
          );
        })}
      </ul>
    </fieldset>
  );
}
