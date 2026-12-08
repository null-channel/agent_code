// The agents of the computer a new session runs on. With a checkout there: the list that
// checkout's project sees (`agent/list {project_id}`, which reaches its computer). Without
// one: that computer's own agents (`agent/list {machine_id}`; for this computer, the
// server's list the view holds).

import { isUnavailable, type RunOnChoice } from "@agentcode/client";
import type { AgentInfo, MachineId } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { useConnectionInfo, useServerView } from "../hooks/app";
import { useProjectAgents } from "../trust/agents";
import { errorMessage } from "../trust/trust";

export interface RunOnAgents {
  /** The agents to offer: until the computer's own list arrives, what is known. */
  readonly agents: readonly AgentInfo[];
  /** Why the list could not be read, in a sentence; null when it could. */
  readonly note: string | null;
}

export function useRunOnAgents(choice: RunOnChoice | undefined, computer: string): RunOnAgents {
  const view = useServerView();
  const member = choice?.member ?? null;
  const machineId = member === null ? (choice?.machineId ?? null) : null;
  const projectAgents = useProjectAgents(member?.project.id ?? null);
  const machineAgents = useMachineAgents(machineId);
  if (member !== null) {
    const here = member.machineId === null;
    if (projectAgents.error !== null) {
      return {
        // Until the project's own list arrives (or when it cannot be read), this server's
        // list for a checkout here; nothing known for one on another computer.
        agents: here ? view.agents : [],
        note: here
          ? `This project's agents could not be listed (${projectAgents.error}); showing the server's.`
          : `The agents on ${computer} could not be listed (${projectAgents.error}).`,
      };
    }
    return { agents: projectAgents.agents ?? (here ? view.agents : []), note: null };
  }
  if (machineId === null) return { agents: view.agents, note: null };
  if (machineAgents.error !== null) {
    return {
      agents: [],
      note: machineAgents.unavailable
        ? `${computer} is not connected.`
        : `The agents on ${computer} could not be listed (${machineAgents.error}).`,
    };
  }
  return { agents: machineAgents.agents ?? [], note: null };
}

interface MachineAgents {
  readonly agents: readonly AgentInfo[] | null;
  readonly error: string | null;
  readonly unavailable: boolean;
}

/** `agent/list {machine_id}`, asked again when the machine's status changes. */
function useMachineAgents(machineId: MachineId | null): MachineAgents {
  const info = useConnectionInfo();
  const view = useServerView();
  const call = info?.call;
  const status = machineId === null ? "" : view.machines.find((m) => m.id === machineId)?.status;
  const key = `${machineId ?? ""}\u0000${status ?? ""}`;
  const [state, setState] = useState<MachineAgents & { key: string }>({
    key: "",
    agents: null,
    error: null,
    unavailable: false,
  });

  useEffect(() => {
    if (call === undefined || machineId === null) return;
    let live = true;
    call("agent/list", { machine_id: machineId }).then(
      (r) => {
        if (live) setState({ key, agents: r.agents ?? [], error: null, unavailable: false });
      },
      (err: unknown) => {
        if (live) {
          setState({
            key,
            agents: null,
            error: errorMessage(err),
            unavailable: isUnavailable(err),
          });
        }
      },
    );
    return () => {
      live = false;
    };
  }, [call, machineId, key]);

  if (state.key !== key) return { agents: null, error: null, unavailable: false };
  return state;
}
