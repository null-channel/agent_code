import {
  isClientError,
  isRpcError,
  isUnavailable,
  machineById,
  newIdempotencyKey,
  type ServerView,
} from "@agentcode/client";
import type { Project, ProjectId, SessionCreateParams, SessionId } from "@agentcode/protocol";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { availabilityNote, defaultAgent, selectable } from "../../app/session/AgentChoice";
import { type StartChoice, type StartPicker, startPickers } from "../../app/session/start-config";
import { WorktreeBase } from "../../common/components/WorktreeBase";
import { QUESTIONS } from "../../common/questions";
import { needsTrust, originLabel } from "../../common/trust/trust";
import { describeError } from "../../features/composer/errors";
import { onCurrentConnection } from "../chat/connection";
import type { Active } from "../connection";
import { useSessionAgents } from "./agents";
import "./new-session.css";

type Workspace = "worktree" | "in_place";

interface NewSessionProps {
  readonly active: Active;
  readonly view: ServerView;
  readonly onCreated: (id: SessionId) => void;
}

function projectAvailable(view: ServerView, project: Project): boolean {
  return (
    project.machine_id === undefined ||
    machineById(view, project.machine_id)?.status === "connected"
  );
}

export function NewSession({ active, view, onCreated }: NewSessionProps) {
  const { client, info, online } = active;
  const [projectChoice, setProjectChoice] = useState<ProjectId | null>(null);
  const [agentChoice, setAgentChoice] = useState("");
  const [base, setBase] = useState("");
  const [workspace, setWorkspace] = useState<Workspace>("worktree");
  const [branch, setBranch] = useState("");
  const [title, setTitle] = useState("");
  const [picked, setPicked] = useState<StartChoice>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submitting = useRef(false);
  const mounted = useRef(false);
  const attempt = useRef<{ readonly input: string; readonly key: string } | null>(null);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const synced = online && view.sync === "synced";
  const canOperate = info.scopes.includes("operate");
  const projects = view.projects.filter((project) => !project.archived && project.id !== QUESTIONS);
  const project =
    projectChoice === null
      ? (projects.find((entry) => projectAvailable(view, entry)) ?? projects[0])
      : projects.find((entry) => entry.id === projectChoice);
  const machine =
    project?.machine_id === undefined ? undefined : machineById(view, project.machine_id);
  const available = project !== undefined && projectAvailable(view, project);
  const capabilities =
    project?.machine_id === undefined ? info.capabilities : machine?.capabilities;
  const canWorktree = project?.git === true && capabilities?.workspace.worktrees === true;
  const inWorktree = canWorktree && workspace === "worktree";
  const {
    agents,
    error: agentError,
    reload,
  } = useSessionAgents(
    client,
    synced && available && canOperate ? project : undefined,
    view.agents,
  );
  const options = agents ?? [];
  const last = project === undefined ? undefined : view.sessionsByProject[project.id]?.[0];
  const agentId = defaultAgent(options, agentChoice, last?.agent_id);
  const agent = options.find((entry) => entry.id === agentId);
  const pickers = startPickers(agent, picked, undefined);
  const canStart = synced && available && canOperate && agent !== undefined;

  const start = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!canStart || project === undefined || submitting.current) return;
    const params: SessionCreateParams = {
      agent_id: agentId,
      project_id: project.id,
    };
    if (title.trim()) params.title = title.trim();
    if (inWorktree) {
      params.workspace = { mode: "worktree" };
      if (base.trim()) params.workspace.base_ref = base.trim();
      if (branch.trim()) params.workspace.branch = branch.trim();
    }
    if (pickers.config !== undefined) params.config = pickers.config;

    const input = JSON.stringify(params);
    const key = attempt.current?.input === input ? attempt.current.key : newIdempotencyKey();
    attempt.current = { input, key };
    submitting.current = true;
    setBusy(true);
    setError(null);
    let id: SessionId;
    try {
      const { session } = await onCurrentConnection(client, (options) =>
        client.call("session/create", params, { ...options, idempotencyKey: key }),
      );
      id = session.id;
    } catch (failure) {
      if (mounted.current) {
        if (isUnavailable(failure)) {
          // The relay may have lost the response after the target created the session.
          setError(
            `${machine?.name ?? "The project's computer"} is disconnected. Retry with the same options after it reconnects.`,
          );
        } else if (isRpcError(failure) || isClientError(failure, "too_large")) {
          attempt.current = null;
          setError(describeError(failure));
        } else {
          setError("Couldn’t confirm creation. Retry with the same options to avoid a duplicate.");
        }
      }
      return;
    } finally {
      submitting.current = false;
      if (mounted.current) setBusy(false);
    }
    if (mounted.current) onCreated(id);
  };

  let blocker: string | null = null;
  if (!canOperate)
    blocker = "This connection is read only. Starting a session requires operate access.";
  else if (!online) blocker = "Waiting for the server to reconnect…";
  else if (!synced) blocker = "Loading projects…";
  else if (projects.length === 0) blocker = "Add a project on the server to start a session.";
  else if (project === undefined) blocker = "Choose an available project.";
  else if (!available) blocker = `${machine?.name ?? "The project's computer"} is disconnected.`;
  else if (agentError === null && agents === null) blocker = "Loading agents…";
  else if (agents !== null && options.length === 0)
    blocker = "No agents are configured for this project.";
  else if (agents !== null && agent === undefined)
    blocker = "None of this project's agents can start.";

  return (
    <form className="mobile-new-session" aria-label="Session setup" onSubmit={start}>
      <fieldset disabled={busy || !canOperate}>
        <label>
          Project
          <select
            value={project?.id ?? ""}
            disabled={!synced || projects.length === 0}
            onChange={(event) => {
              setProjectChoice(
                projects.find((entry) => entry.id === event.target.value)?.id ?? null,
              );
              setAgentChoice("");
              setWorkspace("worktree");
              setBranch("");
              setBase("");
              setPicked({});
              setError(null);
            }}
          >
            {project === undefined && <option value="">Select a project</option>}
            {projects.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.name} · {entry.root}
                {entry.machine_id !== undefined &&
                  ` · ${machineById(view, entry.machine_id)?.name ?? entry.machine_id}`}
              </option>
            ))}
          </select>
        </label>
        {needsTrust(project) && (
          <p className="mobile-new-session-note">
            This project’s own agents and settings are available after you review and trust it on
            the server.
          </p>
        )}
        <label>
          Agent
          <select
            value={agentId}
            disabled={!synced || !available || agent === undefined}
            onChange={(event) => {
              setAgentChoice(event.target.value);
              setPicked({});
              setError(null);
            }}
          >
            {agent === undefined && <option value="">Select an agent</option>}
            {options.map((entry) => {
              const note = availabilityNote(entry);
              return (
                <option key={entry.id} value={entry.id} disabled={!selectable(entry)}>
                  {entry.name}
                  {entry.origin !== undefined && ` · ${originLabel(entry.origin)}`}
                  {note !== null && ` · ${note}`}
                </option>
              );
            })}
          </select>
        </label>
        {options
          .filter((entry) => !selectable(entry))
          .map((entry) => (
            <p className="mobile-new-session-note" key={entry.id}>
              {entry.name} · {entry.probe?.message || availabilityNote(entry)}
            </p>
          ))}
        {project !== undefined && (
          <label>
            Workspace
            <select
              value={inWorktree ? "worktree" : "in_place"}
              disabled={!canWorktree}
              onChange={(event) => {
                setWorkspace(event.target.value === "worktree" ? "worktree" : "in_place");
                setError(null);
              }}
            >
              {canWorktree && <option value="worktree">New git worktree</option>}
              <option value="in_place">In place</option>
            </select>
          </label>
        )}
        {inWorktree && <WorktreeBase value={base} onChange={setBase} disabled={busy} />}
        {inWorktree && (
          <label>
            Branch (optional)
            <input
              value={branch}
              placeholder="Auto-generated"
              spellCheck={false}
              autoCapitalize="none"
              onChange={(event) => setBranch(event.target.value)}
            />
          </label>
        )}
        <label>
          Title (optional)
          <input
            value={title}
            placeholder="Named from the first message"
            onChange={(event) => setTitle(event.target.value)}
          />
        </label>
        {(pickers.model !== null || pickers.effort !== null) && (
          <details className="mobile-new-session-options">
            <summary>Model and reasoning options</summary>
            {pickers.model !== null && (
              <OptionPicker picker={pickers.model} pick={(model) => setPicked({ model })} />
            )}
            {pickers.effort !== null && (
              <OptionPicker
                picker={pickers.effort}
                pick={(effort) => setPicked({ ...picked, effort })}
              />
            )}
          </details>
        )}
      </fieldset>
      {blocker !== null && (
        <p className="mobile-new-session-note" role="status">
          {blocker}
        </p>
      )}
      {agentError !== null && (
        <div>
          <p className="mobile-new-session-error" role="alert">
            Couldn’t load agents. {agentError}
          </p>
          <button className="mobile-new-session-retry" type="button" onClick={reload}>
            Reload agents
          </button>
        </div>
      )}
      {error !== null && (
        <p className="mobile-new-session-error" role="alert">
          {error}
        </p>
      )}
      <button className="mobile-new-session-start" type="submit" disabled={!canStart || busy}>
        {busy ? "Starting session…" : "Start session"}
      </button>
    </form>
  );
}

function OptionPicker({ picker, pick }: { picker: StartPicker; pick: (value: string) => void }) {
  return (
    <label>
      {picker.label}
      <select value={picker.value ?? ""} onChange={(event) => pick(event.target.value)}>
        {picker.value === null && <option value="">Agent default</option>}
        {picker.choices.map((choice) => (
          <option key={choice.value} value={choice.value}>
            {choice.label}
          </option>
        ))}
      </select>
    </label>
  );
}
