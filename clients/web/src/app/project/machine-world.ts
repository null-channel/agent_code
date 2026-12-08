// Test helper: the sidebar's test world with machines. This server ("devbox") relays the
// machines held in `machines`, can create projects, and can push. `agent/list` with a
// `machine_id` answers with that machine's agents; `project/create` clones (a project on the
// machine named, with the repository's remote), and can be held or made to fail.

import type { AgentInfo, Machine, MachineId, Project, ProjectId } from "@agentcode/protocol";
import { INIT_RESULT, type Received } from "../../test/fake-server";
import { AGENT, project, type summary, TS, World } from "../sidebar/test-world";

export const REMOTE = { url: "https://github.com/me/webapp", key: "github.com/me/webapp" };

export function machine(id: string, name: string, extra: Partial<Machine> = {}): Machine {
  return {
    id: id as MachineId,
    name,
    target: { ssh: { host: name } } as Machine["target"],
    status: "connected",
    created_at: TS,
    capabilities: {
      workspace: { checkpoints: true, worktrees: true, push: true },
      projects: { create: true },
    },
    ...extra,
  };
}

export class MachineWorld extends World {
  machines: Machine[];
  /** The agents `agent/list {machine_id}` answers with, by machine. */
  readonly machineAgents = new Map<string, AgentInfo[]>();
  /** Holds `project/create` until `finishClone`. */
  holdClone = false;
  private heldClone: Received | null = null;
  /** `project/create` fails with this. */
  cloneError: { code: number; message: string; data?: unknown } | null = null;
  private clones = 0;

  constructor(
    projects: Project[],
    sessions: ReturnType<typeof summary>[],
    machines: Machine[],
    options: { push?: boolean } = {},
  ) {
    super(projects, sessions);
    this.machines = machines;
    this.server.handshake = () => ({
      ...INIT_RESULT,
      capabilities: {
        workspace: { checkpoints: true, worktrees: false, push: options.push ?? true },
        machines: true,
        projects: { create: true },
      },
    });
    const base = this.server.handler;
    this.server.handler = (req, server) => {
      switch (req.method) {
        case "machine/list":
          return { machines: this.machines };
        case "agent/list": {
          const id = req.params.machine_id;
          if (typeof id !== "string") return base(req, server);
          const held = this.machines.find((m) => m.id === id);
          if (held?.status !== "connected") {
            throw { code: -32008, message: "not connected", data: { machine_id: id } };
          }
          return { agents: this.machineAgents.get(id) ?? [AGENT] };
        }
        case "project/create":
          if (this.cloneError !== null) throw this.cloneError;
          if (this.holdClone) {
            this.heldClone = req;
            return undefined;
          }
          return { project: this.clone(req) };
        case "project/remove": {
          const id = req.params.project_id;
          const gone = this.projects.find((p) => p.id === id);
          if (gone === undefined) throw { code: -32004, message: "no such project" };
          this.projects = this.projects.filter((p) => p.id !== id);
          this.emit("project.changed", { project: gone, removed: true, reason: "removed" });
          return {};
        }
        default:
          return base(req, server);
      }
    };
  }

  /** Answers the held `project/create`. */
  finishClone(): void {
    const req = this.heldClone;
    if (req === null) return;
    this.heldClone = null;
    this.server.send({ jsonrpc: "2.0", id: req.id, result: { project: this.clone(req) } });
  }

  private clone(req: Received): Project {
    this.clones += 1;
    const machineId = req.params.machine_id as string | undefined;
    const made = project(`prj_clone${this.clones}`, "webapp", {
      root: "/home/me/code/webapp",
      remote: REMOTE,
      ...(machineId !== undefined ? { machine_id: machineId as MachineId } : {}),
    });
    this.projects.push(made);
    this.emit("project.changed", { project: made, removed: false, reason: "added" });
    return made;
  }
}

/** The webapp repository's checkout on this computer (`prj_here`). */
export const HERE = project("prj_here", "webapp", { remote: REMOTE });

/** The webapp repository's checkout on the laptop (`prj_there`). */
export function there(machineId = "mch_laptop"): Project {
  return project("prj_there", "webapp", {
    root: "/Users/me/webapp",
    remote: REMOTE,
    machine_id: machineId as MachineId,
  });
}

export function ids(projects: readonly { id: ProjectId }[]): string[] {
  return projects.map((p) => p.id);
}
