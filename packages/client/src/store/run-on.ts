// Where a new session of a group runs: the computers offered and the default. Pure
// functions of a `ServerView`, a group and this server's own capabilities.

import type { Machine, MachineId, ServerCapabilities } from "@agentcode/protocol";
import { type GroupMember, type RepoGroup, sessionsOfGroup } from "./groups.js";
import { sessionMachine } from "./machines.js";
import type { ServerView } from "./server-store.js";

/** One computer a new session of a group can run on. */
export interface RunOnChoice {
  /** The machine; null for this computer (the server the client talks to). */
  readonly machineId: MachineId | null;
  /** The machine as held; null for this computer. */
  readonly machine: Machine | null;
  /**
   * The group's checkout there, when it has one. When null, the repository is cloned there
   * first (`ensureCheckout`).
   */
  readonly member: GroupMember | null;
}

function canCreate(capabilities: ServerCapabilities | undefined): boolean {
  return capabilities?.projects?.create === true;
}

/**
 * The computers a new session of `group` can run on: this computer and every connected
 * machine. Those with a checkout of the group come first, then those without; this
 * computer before the machines, machines in `machine/list` order. A computer without a
 * checkout is offered only when the group has a remote and that computer's server can
 * create a project (`capabilities.projects.create`; for this computer, `local`, the
 * capabilities from `initialize`). A checkout on a machine that is not connected is not
 * offered.
 */
export function runOnChoices(
  view: ServerView,
  group: RepoGroup,
  local: ServerCapabilities | undefined,
): RunOnChoice[] {
  const memberOn = (id: MachineId | null): GroupMember | null =>
    group.members.find((m) => m.machineId === id) ?? null;
  const withMember: RunOnChoice[] = [];
  const without: RunOnChoice[] = [];
  const offer = (choice: RunOnChoice, capabilities: ServerCapabilities | undefined) => {
    if (choice.member !== null) withMember.push(choice);
    else if (group.remote !== null && canCreate(capabilities)) without.push(choice);
  };
  offer({ machineId: null, machine: null, member: memberOn(null) }, local);
  for (const machine of view.machines) {
    if (machine.status !== "connected") continue;
    offer({ machineId: machine.id, machine, member: memberOn(machine.id) }, machine.capabilities);
  }
  return [...withMember, ...without];
}

/**
 * The computer a new session of `group` runs on unless the person picks another, among
 * `choices` (from `runOnChoices`): where the group's newest session ran, else this
 * computer when it has a checkout, else the first member's computer, else the first
 * choice. Undefined when there is no choice at all.
 */
export function defaultRunOn(
  view: ServerView,
  group: RepoGroup,
  choices: readonly RunOnChoice[],
): RunOnChoice | undefined {
  const find = (id: MachineId | null | undefined) =>
    id === undefined ? undefined : choices.find((c) => c.machineId === id);
  const newest = sessionsOfGroup(view, group)[0];
  const byNewest = newest === undefined ? undefined : find(sessionMachine(view, newest));
  if (byNewest !== undefined) return byNewest;
  const local = find(null);
  if (local !== undefined && local.member !== null) return local;
  for (const m of group.members) {
    const c = find(m.machineId);
    if (c !== undefined) return c;
  }
  return choices[0];
}
