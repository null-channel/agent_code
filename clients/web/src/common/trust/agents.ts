// The agents as one project sees them: `agent/list` with its `project_id`, so a trusted
// project's own agents are included (origin `project`) in place of agents with the same id.
// Asked again whenever the project's trust changes, when the project changes, and when the
// server's agents change.

import type { AgentInfo, Project, ProjectId } from "@agentcode/protocol";
import { useEffect, useMemo, useState } from "react";
import { QUESTIONS } from "../../common/questions";
import { useConnectionInfo, useServerView } from "../hooks/app";
import { useTrust } from "./context";
import { errorMessage } from "./trust";

export interface ProjectAgents {
  /** The project's view of the agents; null until it has arrived (or with no project). */
  readonly agents: readonly AgentInfo[] | null;
  readonly error: string | null;
}

export function useProjectAgents(projectId: string | null | undefined): ProjectAgents {
  const info = useConnectionInfo();
  const view = useServerView();
  const project = projectId == null ? undefined : view.projects.find((p) => p.id === projectId);
  const trusted = project?.trusted === true;
  const exists = project !== undefined || projectId === QUESTIONS;
  const [state, setState] = useState<{
    key: string;
    agents: AgentInfo[] | null;
    error: string | null;
  }>({ key: "", agents: null, error: null });
  const call = info?.call;
  // A server-wide agent change can change what the project sees.
  const serverAgents = view.agents;
  const revision = useTrust().changes.get(projectId ?? "") ?? 0;
  const key = `${projectId ?? ""}\u0000${trusted}`;

  useEffect(() => {
    void serverAgents;
    void revision;
    if (call === undefined || projectId == null || !exists) return;
    let live = true;
    call("agent/list", { project_id: projectId as ProjectId }).then(
      (r) => {
        if (live) setState({ key, agents: r.agents ?? [], error: null });
      },
      (err: unknown) => {
        if (live) setState({ key, agents: null, error: errorMessage(err) });
      },
    );
    return () => {
      live = false;
    };
  }, [call, projectId, exists, key, serverAgents, revision]);

  if (state.key !== key) return { agents: null, error: null };
  return { agents: state.agents, error: state.error };
}

/**
 * Agent display names by id as a project sees them: a trusted project's own agents by the
 * names its files give them, every other agent by the server's list. Only a trusted project
 * is asked about (an untrusted one sees the server's list).
 */
export function useAgentNames(project: Project | null | undefined): ReadonlyMap<string, string> {
  const view = useServerView();
  const { agents } = useProjectAgents(project?.trusted === true ? project.id : null);
  return useMemo(() => {
    const names = new Map(view.agents.map((a) => [a.id, a.name]));
    for (const a of agents ?? []) names.set(a.id, a.name);
    return names;
  }, [view.agents, agents]);
}
