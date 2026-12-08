// Test data for machines, projects with remotes and session summaries.

import type { Machine, Project, SessionSummary } from "@agentcode/protocol";

export const TS = "2026-01-01T00:00:00.000Z";

export function project(
  id: string,
  name: string,
  extra: { key?: string; machine?: string; position?: number; archived?: boolean } = {},
): Project {
  const p: Project = { id: id as Project["id"], name, root: `/${name}`, git: true, created_at: TS };
  if (extra.key !== undefined) p.remote = { key: extra.key, url: `https://${extra.key}.git` };
  if (extra.machine !== undefined) p.machine_id = extra.machine as Machine["id"];
  if (extra.position !== undefined) p.position = extra.position;
  if (extra.archived !== undefined) p.archived = extra.archived;
  return p;
}

export function machine(
  id: string,
  status = "connected",
  create = true,
  name: string = id.slice(4),
): Machine {
  return {
    id: id as Machine["id"],
    name,
    status,
    target: { ssh: { host: name } },
    created_at: TS,
    capabilities: { workspace: { checkpoints: true, worktrees: true }, projects: { create } },
  } as Machine;
}

export function summary(id: string, projectId: string, created: string): SessionSummary {
  return {
    id: id as SessionSummary["id"],
    project_id: projectId as SessionSummary["project_id"],
    agent_id: "mock",
    archived: false,
    status: "idle",
    workspace: { mode: "in_place", path: "/p" },
    created_at: created,
    updated_at: created,
  };
}
