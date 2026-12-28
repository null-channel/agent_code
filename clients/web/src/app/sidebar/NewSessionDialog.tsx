// Starting a session: a project, an agent with the model and effort it starts on (when it
// offers them), the computer it runs on when there is more than one to choose from and,
// where the server and project support it, a git worktree. With no project yet, or on
// request, the project is added right here by its directory. Agents known not to work (not
// installed, not signed in) are listed but disabled, with the reason and what the server
// says to do about it. An agent not checked yet, or whose check failed, can still be chosen:
// the server does not refuse it, and with `--no-probe` (or while the first checks run) every
// agent is unchecked.
//
// No title is asked for: the server names the session from its first prompt, the agent's
// title follows, and "Rename…" in the session's menu changes it afterwards.
//
// A project is its repository: checkouts of one repository on several computers are one
// entry, and "Run on" picks the checkout (or clones it to a computer that has none). The
// agents are listed as the chosen checkout sees them (`agent/list` with its id): a trusted
// project's own agents are included, in place of agents with the same id, and every agent
// carries a badge saying where it comes from. A project with configuration of its own that
// is not trusted gets a one-line banner with the trust dialog; a session refused because the
// project is not trusted says so and offers the same.

import { projectGroups, type RepoGroup, sessionsOfGroup } from "@agentcode/client";
import type { Project, ProjectId } from "@agentcode/protocol";
import { type FormEvent, useEffect, useMemo, useState } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { SelectField, TextField } from "../../common/components/Field";
import { WorktreeBase } from "../../common/components/WorktreeBase";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { useRunOnAgents } from "../../common/run-on/agents";
import { RunOnMenu } from "../../common/run-on/RunOnMenu";
import { groupOfOne, useRunOn } from "../../common/run-on/run-on";
import { busyLabel, StartErrorView } from "../../common/run-on/StartErrorView";
import { type StartError, startOn } from "../../common/run-on/start";
import { TrustBanner } from "../../common/trust/TrustBanner";
import { navigate, pathOf } from "../router";
import { AgentChoice, defaultAgent, lastAgent, selectable } from "../session/AgentChoice";
import { StartPickers, useStartConfig } from "../session/StartPickers";
import { blocksSessionStart } from "../session/start-config";
import { AddProjectInline } from "./AddProjectInline";

export interface NewSessionDialogProps {
  readonly open: boolean;
  readonly onClose: () => void;
  /** The project to preselect. */
  readonly projectId?: ProjectId | null;
  /** The agent to preselect (`:new <agent>`), when the project offers it. */
  readonly agentId?: string | null;
}

export function NewSessionDialog({ open, onClose, projectId, agentId }: NewSessionDialogProps) {
  if (!open) return null;
  return (
    <NewSessionForm onClose={onClose} projectId={projectId ?? null} agentId={agentId ?? null} />
  );
}

/** What the project select says for a project: its name and where it is. */
function optionLabel(group: RepoGroup): string {
  const where =
    group.members.length > 1 && group.remote !== null
      ? group.remote.url
      : group.primary.project.root;
  return `${group.name} (${where})`;
}

function NewSessionForm({
  onClose,
  projectId,
  agentId,
}: {
  onClose: () => void;
  projectId: string | null;
  agentId: string | null;
}) {
  const view = useServerView();
  const info = useConnectionInfo();
  // The choices start empty and fall back to a default until the person picks one, so a
  // list that arrives after the dialog opened (or changes meanwhile) is still used.
  const [projectChoice, setProject] = useState<string>(projectId ?? "");
  const [agentChoice, setAgent] = useState<string>(agentId ?? "");
  // A project added here counts at once: the server's event for it may come a moment after
  // the answer. Once the server's list has it, the list alone is followed again.
  const [added, setAdded] = useState<Project | null>(null);
  const [adding, setAdding] = useState(false);
  // Archived projects are not offered. Adding the directory of an archived project brings it
  // back: it counts as added until the server's list has it unarchived.
  const groups = projectGroups(view);
  const offered = useMemo(() => groups.filter((g) => !g.archived), [groups]);
  const listed =
    added !== null && offered.some((g) => g.members.some((m) => m.project.id === added.id));
  useEffect(() => {
    if (listed) setAdded(null);
  }, [listed]);
  const options = added !== null && !listed ? [...offered, groupOfOne(added)] : offered;
  const group =
    options.find((g) => g.members.some((m) => m.project.id === projectChoice)) ?? options[0];
  // The select's value: the project's first checkout stands for it.
  const project = group?.primary.project.id ?? "";

  const runOn = useRunOn(group);
  const choice = runOn.choice;
  const computer = choice === undefined ? "" : runOn.nameOf(choice);
  // The checkout the session starts in; none when it is to be cloned first.
  const target = choice?.member?.project;
  const { agents, note } = useRunOnAgents(choice, computer);
  const usable = agents.filter(selectable);
  // Unless one is picked: the agent the chosen project's last session used.
  const agent = defaultAgent(
    agents,
    agentChoice,
    lastAgent(group === undefined ? undefined : sessionsOfGroup(view, group)),
  );
  const startConfig = useStartConfig(agents.find((a) => a.id === agent));
  const [base, setBase] = useState("");
  const [worktree, setWorktree] = useState(true);
  const [branch, setBranch] = useState("");
  const [error, setError] = useState<StartError | null>(null);
  const [phase, setPhase] = useState<"cloning" | "starting" | null>(null);
  const busy = phase !== null;

  function resetWorktree() {
    setWorktree(true);
    setBranch("");
    setBase("");
  }

  const canWorktree =
    runOn.capabilities?.workspace.worktrees === true &&
    (target !== undefined ? target.git === true : group?.remote != null);
  const canOperate = info?.scopes.includes("operate") ?? false;
  // A refusal for lack of trust is over once the project is trusted.
  const chosenTrusted = target?.trusted === true;
  useEffect(() => {
    if (chosenTrusted) setError((e) => (e?.trust === true ? null : e));
  }, [chosenTrusted]);

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (info === null || busy || !canOperate || blocksSessionStart(startConfig.pickers)) return;
    if (group === undefined || choice === undefined) {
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
    setPhase("starting");
    setError(null);
    try {
      const result = await startOn({
        call: info.call,
        group,
        choice,
        computer,
        capabilities: runOn.capabilities,
        agentId: agent,
        config: startConfig.pickers.config,
        ...(canWorktree && worktree
          ? {
              workspace: {
                mode: "worktree",
                ...(base.trim() ? { base_ref: base.trim() } : {}),
                ...(branch.trim() ? { branch: branch.trim() } : {}),
              },
            }
          : {}),
        onPhase: setPhase,
      });
      if (!result.ok) {
        setError(result.error);
        return;
      }
      startConfig.remember();
      onClose();
      navigate(pathOf("s", result.session.id));
    } finally {
      setPhase(null);
    }
  };

  const formId = "new-session-form";
  const pickers =
    startConfig.pickers.model !== null ||
    startConfig.pickers.effort !== null ||
    runOn.choices.length > 1;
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
              busy ||
              info === null ||
              !canOperate ||
              project === "" ||
              agent === "" ||
              adding ||
              blocksSessionStart(startConfig.pickers)
            }
          >
            {busyLabel(phase, computer) ?? "Start session"}
          </Button>
        </>
      }
    >
      <form id={formId} className="flex flex-col gap-3" onSubmit={onSubmit}>
        {options.length === 0 || adding ? (
          <AddProjectInline
            first={options.length === 0}
            onAdded={(p) => {
              setAdded(p);
              setProject(p.id);
              setAdding(false);
              resetWorktree();
              setError(null);
            }}
            {...(options.length === 0 ? {} : { onBack: () => setAdding(false) })}
          />
        ) : (
          <div className="flex flex-col gap-1">
            <SelectField
              label="Project"
              value={project}
              onChange={(e) => {
                setProject(e.target.value);
                resetWorktree();
                setError(null);
              }}
            >
              {options.map((g) => (
                <option key={g.key} value={g.primary.project.id}>
                  {optionLabel(g)}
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
        <TrustBanner
          projectId={adding ? "" : (target?.id ?? "")}
          className="-mx-1 rounded-md border"
        />
        <AgentChoice agents={agents} value={agent} onChange={setAgent} />
        {pickers ? (
          <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
            <StartPickers state={startConfig} disabled={!canOperate || busy} />
            <RunOnMenu
              runOn={runOn}
              disabled={!canOperate || busy}
              onPicked={() => {
                setError(null);
                resetWorktree();
              }}
            />
          </div>
        ) : null}
        {agents.length > 0 && usable.length === 0 ? (
          <p className="text-sm text-muted" data-testid="no-usable-agent">
            None of these agents can be started on this server yet; each one says why.
          </p>
        ) : null}
        {note !== null ? <p className="text-xs text-muted">{note}</p> : null}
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
              <>
                <WorktreeBase value={base} onChange={setBase} disabled={busy} />
                <TextField
                  label="Branch"
                  placeholder="Optional; the server names it otherwise"
                  value={branch}
                  onChange={(e) => setBranch(e.target.value)}
                  spellCheck={false}
                />
              </>
            ) : null}
          </div>
        ) : null}
        {!canOperate && info !== null ? (
          <p className="text-sm text-muted">
            This connection cannot start sessions (no operate scope).
          </p>
        ) : null}
        <StartErrorView error={error} />
      </form>
    </Dialog>
  );
}
