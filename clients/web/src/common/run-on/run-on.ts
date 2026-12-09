// Where a new session of a repository runs: the computers offered ("Run on"), the one
// chosen, and what is known about each (its name, its server's capabilities). With no
// machines there is one choice, this computer, and nothing about it is shown. Also the
// names the lists and pages say a session's or a checkout's computer by.

import {
  defaultRunOn,
  type GroupMember,
  groupKeyOf,
  machineById,
  type RepoGroup,
  type RunOnChoice,
  runOnChoices,
  sessionMachine,
} from "@agentcode/client";
import type {
  MachineId,
  Project,
  ProjectId,
  ServerCapabilities,
  SessionSummary,
} from "@agentcode/protocol";
import { useState } from "react";
import { useConnectionInfo, useServerView } from "../hooks/app";

export interface RunOn {
  /** The computers offered, those with a checkout first. */
  readonly choices: readonly RunOnChoice[];
  /** The one a session starts on: the person's pick, else the default. */
  readonly choice: RunOnChoice | undefined;
  readonly pick: (machineId: MachineId | null) => void;
  /** The computer's name: a machine's, or this server's for this computer. */
  readonly nameOf: (choice: RunOnChoice) => string;
  /** What the chosen computer's server can do. */
  readonly capabilities: ServerCapabilities | undefined;
}

/** The value of a choice in a `<select>`: the machine's id, empty for this computer. */
export function choiceValue(choice: RunOnChoice): string {
  return choice.machineId ?? "";
}

/** The member a project id names in a group, else the group's primary. */
export function memberOf(group: RepoGroup, projectId: ProjectId | string | null): GroupMember {
  return group.members.find((m) => m.project.id === projectId) ?? group.primary;
}

/**
 * A group of one project, for a project the view does not hold yet (one just added, whose
 * event has not arrived).
 */
export function groupOfOne(project: Project): RepoGroup {
  const member: GroupMember = { project, machineId: project.machine_id ?? null };
  return {
    key: groupKeyOf(project),
    name: project.name,
    remote: project.remote ?? null,
    members: [member],
    primary: member,
    archived: project.archived === true,
    position: project.position ?? null,
  };
}

/** A computer's name by machine id: a machine's, or this server's for this computer (null). */
export function useComputerName(): (machineId: MachineId | null) => string {
  const view = useServerView();
  const info = useConnectionInfo();
  const serverName = info?.server.server.name ?? "This computer";
  return (machineId) =>
    machineId === null
      ? serverName
      : (view.machines.find((m) => m.id === machineId)?.name ?? machineId);
}

/**
 * The name of the computer a session is on when that is not this one; null for a session
 * here (and for one whose project or computer is not held). Rows of a list say where a
 * session is only when it is somewhere else.
 */
export function useOtherComputer(): (session: Pick<SessionSummary, "project_id">) => string | null {
  const view = useServerView();
  return (session) => {
    const id = sessionMachine(view, session);
    if (id === undefined || id === null) return null;
    return machineById(view, id)?.name ?? null;
  };
}

export function useRunOn(group: RepoGroup | undefined): RunOn {
  const view = useServerView();
  const info = useConnectionInfo();
  const local = info?.server.capabilities;
  const [picked, setPicked] = useState<{ key: string; machineId: MachineId | null } | null>(null);
  let choices: RunOnChoice[] = [];
  let choice: RunOnChoice | undefined;
  if (group !== undefined) {
    choices = runOnChoices(view, group, local);
    const mine = picked !== null && picked.key === group.key ? picked.machineId : undefined;
    choice =
      choices.find((c) => mine !== undefined && c.machineId === mine) ??
      defaultRunOn(view, group, choices);
    // Nothing can be offered (a project on a computer that is not connected): its own
    // checkout, so that starting says why it cannot.
    if (choice === undefined) {
      const { machineId } = group.primary;
      const machine =
        machineId === null ? null : (view.machines.find((m) => m.id === machineId) ?? null);
      choice = { machineId, machine, member: group.primary };
    }
  }
  const name = useComputerName();
  return {
    choices,
    choice,
    pick: (machineId) => {
      if (group !== undefined) setPicked({ key: group.key, machineId });
    },
    nameOf: (c) => c.machine?.name ?? name(c.machineId),
    capabilities: choice === undefined ? undefined : capabilitiesOf(choice, local),
  };
}

function capabilitiesOf(
  choice: RunOnChoice,
  local: ServerCapabilities | undefined,
): ServerCapabilities | undefined {
  return choice.machineId === null ? local : choice.machine?.capabilities;
}
