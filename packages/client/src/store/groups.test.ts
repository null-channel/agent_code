import type { Machine, Project, SessionSummary } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { machine, project, summary, TS } from "../test/machines.js";
import {
  groupByKey,
  groupOfProject,
  projectGroups,
  reorderGroupsParams,
  sessionsOfGroup,
} from "./groups.js";
import { sessionMachine, sessionReachable } from "./machines.js";
import { defaultRunOn, runOnChoices } from "./run-on.js";
import { emptyServerView, ServerStore, type ServerView } from "./server-store.js";

function view(
  projects: Project[],
  machines: Machine[] = [],
  sessions: SessionSummary[] = [],
): ServerView {
  const store = new ServerStore();
  store.load({ projects, sessions, agents: [], machines });
  return store.getSnapshot();
}

const APP = "github.com/me/app";

describe("projects grouped by repository", () => {
  const machines = [machine("mch_a"), machine("mch_b")];
  const projects = [
    project("prj_1", "app-on-b", { key: APP, machine: "mch_b", position: 0 }),
    project("prj_2", "lib", { position: 1 }),
    project("prj_3", "app-on-a", { key: APP, machine: "mch_a", position: 2 }),
    project("prj_4", "app", { key: APP, position: 3 }),
    project("prj_5", "notes", { machine: "mch_a", position: 4 }),
  ];

  it("groups by remote key; a project without a remote stands alone", () => {
    const groups = projectGroups(view(projects, machines));
    expect(groups.map((g) => g.key)).toEqual([`remote:${APP}`, "project:prj_2", "project:prj_5"]);
    const app = groups[0];
    // The local member first, then by machine order; named after the local one.
    expect(app?.members.map((m) => [m.project.id, m.machineId])).toEqual([
      ["prj_4", null],
      ["prj_3", "mch_a"],
      ["prj_1", "mch_b"],
    ]);
    expect(app?.name).toBe("app");
    expect(app?.primary.project.id).toBe("prj_4");
    expect(app?.position).toBe(0);
    expect(app?.remote?.key).toBe(APP);
    expect(groups[2]?.remote).toBeNull();
    expect(groups[2]?.primary.machineId).toBe("mch_a");
  });

  it("names a group without a local member after its first member", () => {
    const groups = projectGroups(
      view(
        projects.filter((p) => p.id !== "prj_4"),
        machines,
      ),
    );
    expect(groups[0]?.name).toBe("app-on-a");
    expect(groups[0]?.primary.project.id).toBe("prj_3");
  });

  it("is archived only when every member is", () => {
    const some = view([
      project("prj_1", "a", { key: APP, archived: true }),
      project("prj_2", "b", { key: APP, machine: "mch_a" }),
    ]);
    expect(projectGroups(some)[0]?.archived).toBe(false);
    const all = view([
      project("prj_1", "a", { key: APP, archived: true }),
      project("prj_2", "b", { key: APP, machine: "mch_a", archived: true }),
    ]);
    expect(projectGroups(all)[0]?.archived).toBe(true);
    expect(projectGroups(all)[0]?.position).toBeNull();
  });

  it("is the same array for the same view, and finds a project's group", () => {
    const v = view(projects, machines);
    expect(projectGroups(v)).toBe(projectGroups(v));
    expect(groupOfProject(v, "prj_1")?.key).toBe(`remote:${APP}`);
    expect(groupOfProject(v, "prj_9")).toBeUndefined();
    expect(groupByKey(v, "project:prj_2")?.name).toBe("lib");
    expect(projectGroups(emptyServerView())).toEqual([]);
  });

  it("lists the sessions of every member, newest first", () => {
    const v = view(projects, machines, [
      summary("ses_1", "prj_1", "2026-01-01T00:00:01.000Z"),
      summary("ses_2", "prj_4", "2026-01-01T00:00:03.000Z"),
      summary("ses_3", "prj_2", "2026-01-01T00:00:04.000Z"),
      summary("ses_4", "prj_3", "2026-01-01T00:00:02.000Z"),
    ]);
    const app = groupOfProject(v, "prj_4");
    expect(app && sessionsOfGroup(v, app).map((s) => s.id)).toEqual(["ses_2", "ses_4", "ses_1"]);
    const lib = groupOfProject(v, "prj_2");
    expect(lib && sessionsOfGroup(v, lib).map((s) => s.id)).toEqual(["ses_3"]);
    expect(sessionMachine(v, summary("ses_x", "prj_1", TS))).toBe("mch_b");
    expect(sessionMachine(v, summary("ses_x", "prj_4", TS))).toBeNull();
    expect(sessionMachine(v, summary("ses_x", "prj_9", TS))).toBeUndefined();
  });

  it("gives project/reorder ids that keep each group together", () => {
    const v = view(projects, machines);
    expect(reorderGroupsParams(v, ["project:prj_5", "nope", `remote:${APP}`])).toEqual([
      "prj_5",
      "prj_4",
      "prj_3",
      "prj_1",
      "prj_2",
    ]);
  });
});

describe("where a new session runs", () => {
  const local = { workspace: { checkpoints: true, worktrees: true }, projects: { create: true } };

  it("offers this computer and connected machines, those with a checkout first", () => {
    const machines = [
      machine("mch_a"),
      machine("mch_b", "disconnected"),
      machine("mch_c", "connected", false),
      machine("mch_d"),
    ];
    const v = view(
      [
        project("prj_1", "app", { key: APP, machine: "mch_d" }),
        project("prj_2", "app", { key: APP, machine: "mch_b" }),
      ],
      machines,
    );
    const group = projectGroups(v)[0];
    if (group === undefined) throw new Error("no group");
    const choices = runOnChoices(v, group, local);
    expect(choices.map((c) => [c.machineId, c.member?.project.id ?? null])).toEqual([
      ["mch_d", "prj_1"],
      [null, null],
      ["mch_a", null],
    ]);
    // Without `projects.create` here, this computer is not offered without a checkout.
    const noCreate = runOnChoices(v, group, { workspace: local.workspace });
    expect(noCreate.map((c) => c.machineId)).toEqual(["mch_d", "mch_a"]);
  });

  it("offers only where a project without a remote is", () => {
    const v = view([project("prj_1", "notes", { machine: "mch_a" })], [machine("mch_a")]);
    const group = projectGroups(v)[0];
    if (group === undefined) throw new Error("no group");
    expect(runOnChoices(v, group, local).map((c) => c.machineId)).toEqual(["mch_a"]);
  });

  it("defaults to where the newest session ran, else here, else the first member's", () => {
    const projects = [
      project("prj_1", "app", { key: APP }),
      project("prj_2", "app", { key: APP, machine: "mch_a" }),
    ];
    const machines = [machine("mch_a")];
    const pick = (v: ServerView) => {
      const group = projectGroups(v)[0];
      if (group === undefined) throw new Error("no group");
      return defaultRunOn(v, group, runOnChoices(v, group, local))?.machineId;
    };
    const newest = view(projects, machines, [
      summary("ses_1", "prj_1", "2026-01-01T00:00:01.000Z"),
      summary("ses_2", "prj_2", "2026-01-01T00:00:02.000Z"),
    ]);
    expect(pick(newest)).toBe("mch_a");
    expect(pick(view(projects, machines))).toBeNull();
    expect(pick(view([projects[1] as Project], machines))).toBe("mch_a");
    // The newest session's machine is not connected: fall back to this computer.
    expect(pick(view(projects, [machine("mch_a", "connecting")], newest.sessions.slice()))).toBe(
      null,
    );
    expect(sessionReachable(newest, summary("ses_2", "prj_2", TS))).toBe(true);
    const lost = view(projects, [machine("mch_a", "disconnected")]);
    expect(sessionReachable(lost, summary("ses_2", "prj_2", TS))).toBe(false);
    expect(sessionReachable(lost, summary("ses_1", "prj_1", TS))).toBe(true);
  });
});
