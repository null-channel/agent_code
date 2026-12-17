// Starting a session on the chosen computer: a checkout there first when it has none (a
// clone, which can take minutes), then `session/create` in it. Push after every turn is on
// when the person last chose so and that computer can push.

import {
  type AgentClient,
  ensureCheckout,
  isRpcError,
  isUnavailable,
  type RepoGroup,
  type RunOnChoice,
} from "@agentcode/client";
import type {
  Project,
  ProjectId,
  ServerCapabilities,
  Session,
  SessionConfig,
  SessionCreateParams,
} from "@agentcode/protocol";
import { autoPushDefault } from "../auto-push";
import { errorMessage, isTrustRefusalFor } from "../trust/trust";

/** Why a session could not be started. */
export interface StartError {
  readonly text: string;
  /** What the server added (`data.detail`: the end of what `git` printed, say). */
  readonly detail?: string;
  /** The project refused it for lack of trust. */
  readonly trust: boolean;
  /** The project it was to start in, when there was one. */
  readonly project?: Project;
}

export type StartResult =
  | { readonly ok: true; readonly session: Session; readonly project: Project }
  | { readonly ok: false; readonly error: StartError };

export interface StartRequest {
  /** The connection's call (`ConnectionInfo.call`). */
  readonly call: AgentClient["call"];
  readonly group: RepoGroup;
  readonly choice: RunOnChoice;
  /** The computer's name, for what is said when it cannot be reached. */
  readonly computer: string;
  readonly capabilities: ServerCapabilities | undefined;
  readonly agentId: string;
  readonly config: SessionConfig | undefined;
  readonly workspace?: SessionCreateParams["workspace"];
  readonly onPhase?: (phase: "cloning" | "starting") => void;
}

function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** The config a new session starts with: what was picked, and push after every turn. */
export function startConfig(
  config: SessionConfig | undefined,
  capabilities: ServerCapabilities | undefined,
): SessionConfig | undefined {
  if (capabilities?.workspace.push === true && autoPushDefault(storage())) {
    return { ...config, auto_push: true };
  }
  return config;
}

/** What a failed call says: the server's message, its detail, or that a computer is away. */
export function startError(err: unknown, computer: string, project?: Project): StartError {
  if (isUnavailable(err)) {
    return { text: `${computer} is not connected.`, trust: false, ...(project ? { project } : {}) };
  }
  const detail = isRpcError(err) ? err.data?.detail : undefined;
  return {
    text: errorMessage(err),
    trust: false,
    ...(typeof detail === "string" && detail.trim() !== "" ? { detail: detail.trim() } : {}),
    ...(project ? { project } : {}),
  };
}

export async function startOn(req: StartRequest): Promise<StartResult> {
  const { call, group, choice, computer } = req;
  let project: Project;
  if (choice.member !== null) {
    project = choice.member.project;
  } else {
    req.onPhase?.("cloning");
    try {
      project = await ensureCheckout({ call }, group, choice.machineId);
      req.onPhase?.("starting");
    } catch (err) {
      return { ok: false, error: startError(err, computer) };
    }
  }
  const params: SessionCreateParams = {
    project_id: project.id as ProjectId,
    agent_id: req.agentId,
  };
  if (req.workspace !== undefined) params.workspace = req.workspace;
  const config = startConfig(req.config, req.capabilities);
  if (config !== undefined) params.config = config;
  try {
    const { session } = await call("session/create", params);
    return { ok: true, session, project };
  } catch (err) {
    const trust = await isTrustRefusalFor(call, err, project, req.agentId);
    return { ok: false, error: { ...startError(err, computer, project), trust } };
  }
}
