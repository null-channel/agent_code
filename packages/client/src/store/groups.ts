// Projects grouped by repository: checkouts of one repository (the same `remote.key`) on
// several computers are shown as one project, with the sessions of all of them. A project
// without a remote is a group of its own. Pure functions of a `ServerView`.

import type {
  MachineId,
  Project,
  ProjectId,
  ProjectRemote,
  SessionSummary,
} from "@agentcode/protocol";
import { projectMachine } from "./machines.js";
import type { ServerView } from "./server-store.js";

/** One checkout of a group: a project and the computer it is on (null: this computer). */
export interface GroupMember {
  readonly project: Project;
  readonly machineId: MachineId | null;
}

/** One repository, or one project without a remote, and its checkouts. */
export interface RepoGroup {
  /**
   * Stable while the members' remote stays the same: `remote:<remote.key>` for a
   * repository, `project:<project id>` for a project without a remote.
   */
  readonly key: string;
  /** The local member's name, else the first member's. */
  readonly name: string;
  /** The repository; null for a project without a remote. */
  readonly remote: ProjectRemote | null;
  /**
   * The checkouts: those on this computer first (in project order), then by machine in
   * `machine/list` order, then any on a machine not held. Never empty.
   */
  readonly members: readonly GroupMember[];
  /** The local member when there is one, else the first. */
  readonly primary: GroupMember;
  /** True when every member is archived. */
  readonly archived: boolean;
  /** The lowest `position` of its members; null when none has one. */
  readonly position: number | null;
}

/** The key of the group a project belongs to. */
export function groupKeyOf(project: Project): string {
  return project.remote === undefined ? `project:${project.id}` : `remote:${project.remote.key}`;
}

function buildGroups(view: ServerView): readonly RepoGroup[] {
  const machineRank = new Map<MachineId, number>(view.machines.map((m, i) => [m.id, i]));
  const rank = (m: GroupMember): number =>
    m.machineId === null ? -1 : (machineRank.get(m.machineId) ?? view.machines.length);
  const order: string[] = [];
  const byKey = new Map<string, GroupMember[]>();
  for (const project of view.projects) {
    const key = groupKeyOf(project);
    let members = byKey.get(key);
    if (members === undefined) {
      members = [];
      byKey.set(key, members);
      order.push(key);
    }
    members.push({ project, machineId: projectMachine(project) });
  }
  const out: RepoGroup[] = [];
  for (const key of order) {
    const listed = byKey.get(key) ?? [];
    // A stable sort: members on one computer keep the project order.
    const members = listed
      .map((m, i) => ({ m, i }))
      .sort((a, b) => rank(a.m) - rank(b.m) || a.i - b.i)
      .map(({ m }) => m);
    const primary = members[0];
    if (primary === undefined) continue;
    let position: number | null = null;
    for (const m of members) {
      const p = m.project.position;
      if (typeof p === "number" && (position === null || p < position)) position = p;
    }
    out.push({
      key,
      name: primary.project.name,
      remote: primary.project.remote ?? null,
      members,
      primary,
      archived: members.every((m) => m.project.archived === true),
      position,
    });
  }
  return out;
}

const groupCache = new WeakMap<
  readonly Project[],
  { machines: ServerView["machines"]; groups: readonly RepoGroup[] }
>();

/**
 * The view's projects grouped by repository, in the order `project/list` gives projects
 * (a group where its first project is). Archived groups are included: consumers filter on
 * `archived`. The same array for the same projects and machines.
 */
export function projectGroups(view: ServerView): readonly RepoGroup[] {
  const cached = groupCache.get(view.projects);
  if (cached !== undefined && cached.machines === view.machines) return cached.groups;
  const groups = buildGroups(view);
  groupCache.set(view.projects, { machines: view.machines, groups });
  return groups;
}

/** The group a project belongs to, or undefined when the project is not held. */
export function groupOfProject(view: ServerView, projectId: ProjectId): RepoGroup | undefined {
  return projectGroups(view).find((g) => g.members.some((m) => m.project.id === projectId));
}

/** A group by its key. */
export function groupByKey(view: ServerView, key: string): RepoGroup | undefined {
  return projectGroups(view).find((g) => g.key === key);
}

/** The held sessions of all of a group's members, newest first (as `view.sessions`). */
export function sessionsOfGroup(view: ServerView, group: RepoGroup): readonly SessionSummary[] {
  if (group.members.length === 1) {
    const only = group.members[0];
    return only === undefined ? [] : (view.sessionsByProject[only.project.id] ?? []);
  }
  const ids = new Set<string>(group.members.map((m) => m.project.id));
  return view.sessions.filter((s) => ids.has(s.project_id));
}

/**
 * The `project_ids` for a `project/reorder` that puts the groups in a new order: the groups
 * named in `groupKeys` first, in that order, then the others in their current order; each
 * group's members together, in member order. Unknown keys are ignored.
 */
export function reorderGroupsParams(view: ServerView, groupKeys: readonly string[]): ProjectId[] {
  const groups = projectGroups(view);
  const byKey = new Map(groups.map((g) => [g.key, g]));
  const seen = new Set<string>();
  const ordered: RepoGroup[] = [];
  for (const key of groupKeys) {
    const g = byKey.get(key);
    if (g === undefined || seen.has(key)) continue;
    seen.add(key);
    ordered.push(g);
  }
  for (const g of groups) if (!seen.has(g.key)) ordered.push(g);
  return ordered.flatMap((g) => g.members.map((m) => m.project.id));
}
