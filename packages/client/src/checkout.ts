// Making sure a repository has a checkout on a computer before a session starts there.

import type { MachineId, Project, ProjectCreateParams } from "@agentcode/protocol";
import type { CallOptions } from "./calls.js";
import type { AgentClient } from "./client.js";
import { ClientError } from "./errors.js";
import type { RepoGroup } from "./store/groups.js";

/**
 * The project of `group` on `machineId` (null: this computer). When the group has no
 * checkout there, asks for one first with `project/create {url: remote.url, machine_id}`
 * and returns the project it answers with (which the server view also takes in at once).
 *
 * A clone can take minutes, so the call has no time limit unless `options.timeoutMs` sets
 * one; `options.signal` stops waiting (the server may still finish the clone). Rejects
 * with a `ClientError` of kind `invalid_request` when the group has no checkout there and
 * no remote to clone, and otherwise as `call` does (`isUnavailable` when the machine is not
 * connected, `invalid_state` with `data.detail` when `git` failed).
 */
export async function ensureCheckout(
  client: Pick<AgentClient, "call">,
  group: RepoGroup,
  machineId: MachineId | null,
  options: CallOptions = {},
): Promise<Project> {
  const member = group.members.find((m) => m.machineId === machineId);
  if (member !== undefined) return member.project;
  if (group.remote === null) {
    throw new ClientError(
      "invalid_request",
      `${group.name} has no remote to clone on ${machineId ?? "this computer"}`,
    );
  }
  const params: ProjectCreateParams = { url: group.remote.url };
  if (machineId !== null) params.machine_id = machineId;
  const result = await client.call("project/create", params, {
    ...options,
    timeoutMs: options.timeoutMs ?? 0,
  });
  return result.project;
}
