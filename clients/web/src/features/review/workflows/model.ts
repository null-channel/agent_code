// CONTRACT: adapter for server-local workflow methods until included in ac-protocol.
import type { AgentClient } from "@agentcode/client";
import { EVENTS, type ServerCapabilities } from "@agentcode/protocol";

export const rules = {
  commit_and_push: "Commit and push",
  manual: "Any manual push",
  all: "Manual or automatic push",
  never: "Never",
};
export type Rule = keyof typeof rules;
export type Scalar = string | number | boolean;
export interface Deployment {
  push?: { secret: string; image: string };
  ssh?: { secret: string; host: string; port: number; user: string; script: string };
}

export function deploymentSteps({ push, ssh }: Deployment) {
  return [
    ...(push ? [`Push local Docker image ${push.image} with docr:${push.secret}`] : []),
    ...(ssh
      ? [`Run ${ssh.script} on ${ssh.user}@${ssh.host}:${ssh.port} with ssh:${ssh.secret}`]
      : []),
  ];
}

export interface Hook {
  deployment?: Deployment;
  name: string;
  disabled: boolean;
  project_id?: string;
  workspace: boolean;
  archive: boolean;
  commit_push_archive?: boolean;
  on: string[];
  when: Record<string, Scalar>;
  command: string[];
  next_commands: string[][];
  timeout_secs: number;
}

export interface Workflows {
  archive_after_push: Rule;
  hooks: Hook[];
}

export interface Snapshot {
  session_id?: string | null;
  revision: string;
  supports_commit_push_archive?: boolean;
  supports_deployments?: boolean;
  workflows: Workflows;
  runs: { ticket: number; status: string | null }[];
}

export async function readWorkflows(
  client: AgentClient,
  change?: { revision: string; workflows: Workflows },
  sessionId?: string,
): Promise<Snapshot> {
  const result = (await client.callRaw(
    change ? "workflow/set" : "workflow/get",
    change ?? (sessionId ? { session_id: sessionId } : undefined),
  )) as Snapshot;
  if (
    !Array.isArray(result?.workflows?.hooks) ||
    !Array.isArray(result.runs) ||
    typeof result.revision !== "string"
  ) {
    throw new Error("This server doesn't support workflow editing.");
  }
  return result;
}

export const success = "/data/turn/status";
export const labels = new Map<string, string>([
  ["manual", "Session button"],
  ["success", "Turn succeeds"],
  ["pushed", "Push succeeds"],
  ["turn.completed", "Turn ends (any outcome)"],
  ["workspace.pushed", "Push ends (any outcome)"],
  ["request.opened", "Agent needs input"],
  ["session.created", "Session starts"],
  ["*", "Every event"],
]);
for (const { name } of EVENTS) {
  if (name !== "sync.lost" && !labels.has(name)) labels.set(name, name);
}

export const presets = [
  ["just", "check"],
  ["cargo", "test", "--workspace"],
  ["npm", "test"],
  ["pnpm", "test"],
  ["pytest"],
];

export function newHook(tests = false): Hook {
  return {
    name: tests ? "Run project tests" : "",
    on: ["turn.completed"],
    when: { [success]: "completed" },
    disabled: false,
    workspace: tests,
    archive: false,
    timeout_secs: tests ? 600 : 30,
    command: tests ? ["/usr/bin/env", "just", "check"] : [""],
    next_commands: [],
  };
}

export const finishLabel = "Commit, push and archive";

export function deploymentHook(): Hook {
  return {
    ...newHook(),
    name: "Deploy",
    on: ["manual"],
    command: [],
    when: {},
    timeout_secs: 300,
    deployment: {},
  };
}

export function finishHook(): Hook {
  return {
    ...newHook(),
    name: finishLabel,
    on: ["manual"],
    when: {},
    command: [],
    commit_push_archive: true,
  };
}

export function commands(hook: Hook) {
  return hook.command.length ? [hook.command, ...hook.next_commands] : [];
}

export function commandText(args: string[]) {
  return args.map((arg) => (/^[\w./-]+$/.test(arg) ? arg : JSON.stringify(arg))).join(" ");
}

export function title(hook: Hook) {
  return (
    hook.name.trim() ||
    (hook.deployment && "Deploy") ||
    (hook.commit_push_archive
      ? finishLabel
      : hook.command[0]?.split("/").pop() || "Archive session")
  );
}

export function trigger(hook: Hook) {
  if (hook.on.length !== 1) return "custom";
  if (hook.on[0] === "turn.completed" && hook.when[success] === "completed") return "success";
  if (hook.on[0] === "workspace.pushed" && hook.when["/data/pushed"] === true) return "pushed";
  return hook.on[0] ?? "custom";
}

export function triggerText(hook: Hook) {
  return labels.get(trigger(hook)) ?? hook.on.join(" or ");
}

export function manual(hook: Hook) {
  return trigger(hook) === "manual";
}

export function supportsWorkflows(capabilities: ServerCapabilities) {
  return "workflows" in capabilities && capabilities.workflows === true;
}
