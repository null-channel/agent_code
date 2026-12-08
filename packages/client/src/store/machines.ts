// Machines in the server view: which computer a project or a session is on, and whether
// it can be reached now. This server's own computer has no id; `null` stands for it.

import type {
  Machine,
  MachineChangedData,
  MachineId,
  Project,
  ProjectId,
  SessionSummary,
} from "@agentcode/protocol";
import type { ServerView } from "./server-store.js";

const byIdCache = new WeakMap<readonly Project[], ReadonlyMap<ProjectId, Project>>();

/** A held project by id. */
export function projectById(view: ServerView, id: ProjectId): Project | undefined {
  let map = byIdCache.get(view.projects);
  if (map === undefined) {
    map = new Map(view.projects.map((p) => [p.id, p]));
    byIdCache.set(view.projects, map);
  }
  return map.get(id);
}

/** A held machine by id. */
export function machineById(view: ServerView, id: MachineId): Machine | undefined {
  return view.machines.find((m) => m.id === id);
}

/** The machine a project is on: its `machine_id`, or null for this computer. */
export function projectMachine(project: Project): MachineId | null {
  return project.machine_id ?? null;
}

/**
 * The machine a session runs on: its project's `machine_id`, null for this computer, or
 * undefined when its project is not held.
 */
export function sessionMachine(
  view: ServerView,
  session: Pick<SessionSummary, "project_id">,
): MachineId | null | undefined {
  const project = projectById(view, session.project_id);
  return project === undefined ? undefined : projectMachine(project);
}

/**
 * True when calls for this computer (null) or a machine reach it now: this computer
 * always; a machine when it is held and `connected`.
 */
export function machineReachable(view: ServerView, machineId: MachineId | null): boolean {
  if (machineId === null) return true;
  return machineById(view, machineId)?.status === "connected";
}

/**
 * True when a session's computer can be reached now, so it can be opened and driven. A
 * session whose project is not held counts as reachable (nothing says otherwise).
 */
export function sessionReachable(
  view: ServerView,
  session: Pick<SessionSummary, "project_id">,
): boolean {
  const machineId = sessionMachine(view, session);
  return machineId === undefined || machineReachable(view, machineId);
}

/**
 * True when a `machine.changed` changes what the server lists, so projects and sessions
 * must be listed again: the machine was removed, or it became connected or stopped being
 * connected. `held` is the machine as held before the event.
 */
export function machineChangeNeedsRelist(
  held: Machine | undefined,
  change: MachineChangedData,
): boolean {
  if (change.removed) return true;
  const was = held?.status === "connected";
  const is = change.machine.status === "connected";
  return was !== is;
}
