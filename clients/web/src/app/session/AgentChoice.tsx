// Choosing the agent of a new session: the agents as the project sees them, each with where
// it comes from and, when it cannot simply be started, why and what to do about it. Agents
// known not to work (not installed, not signed in) are listed but cannot be chosen. An agent
// not checked yet, or whose check failed, can: the server does not refuse it, and with
// `--no-probe` (or while the first checks run) every agent is unchecked.

import type { AgentInfo, SessionSummary } from "@agentcode/protocol";
import { useId } from "react";
import { cx } from "../../common/components/cx";
import { own } from "../../common/lookup";
import { Revealed } from "../../common/text/Revealed";
import { OriginBadge } from "../../common/trust/TrustBanner";

const AVAILABILITY: Readonly<Record<string, string>> = {
  not_installed: "not installed",
  unauthenticated: "not signed in",
  error: "failed its check",
  unknown: "not checked yet",
};

/** A saved profile can share a name with a built-in agent. Keep both selectable. */
export function choiceName(agent: AgentInfo, agents: readonly AgentInfo[]): string {
  return agent.origin !== "built_in" &&
    agents.some((a) => a.id !== agent.id && a.name === agent.name)
    ? `${agent.name} (${agent.id})`
    : agent.name;
}

/** A note shown after the agent's name, or null when it is available. */
export function availabilityNote(agent: AgentInfo): string | null {
  if (agent.availability === "available") return null;
  return own(AVAILABILITY, agent.availability) ?? agent.availability;
}

/** Whether the agent can be chosen: everything except a known failure to start it. */
export function selectable(agent: AgentInfo): boolean {
  return agent.availability !== "not_installed" && agent.availability !== "unauthenticated";
}

/** The agent of the newest of `sessions` (a project's): the one a person used there last. */
export function lastAgent(sessions: readonly SessionSummary[] | undefined): string | undefined {
  let found: SessionSummary | undefined;
  for (const s of sessions ?? []) {
    if (found === undefined || s.created_at > found.created_at) found = s;
  }
  return found?.agent_id;
}

/**
 * The agent a new session starts on: `choice` when it can be chosen; else `preferred` (the
 * agent last used in the project, say) when it can; else the first agent known to work, or
 * the first that may. Empty when none can be started.
 */
export function defaultAgent(
  agents: readonly AgentInfo[],
  choice: string,
  preferred?: string | null,
): string {
  const usable = agents.filter(selectable);
  if (usable.some((a) => a.id === choice)) return choice;
  if (preferred != null && usable.some((a) => a.id === preferred)) return preferred;
  return (usable.find((a) => a.availability === "available") ?? usable[0])?.id ?? "";
}

/** The agents as radio buttons: name drawn exactly, where it comes from, and availability. */
export function AgentChoice({
  agents,
  value,
  onChange,
}: {
  readonly agents: readonly AgentInfo[];
  readonly value: string;
  readonly onChange: (id: string) => void;
}) {
  const base = useId();
  return (
    <fieldset className="flex flex-col gap-1">
      <legend className="mb-1 text-sm font-medium">Agent</legend>
      {agents.length === 0 ? <p className="text-sm text-muted">No agents configured.</p> : null}
      <ul className="flex max-h-60 flex-col gap-0.5 overflow-y-auto rounded-md border border-line p-1">
        {agents.map((a, i) => {
          const reason = availabilityNote(a);
          const disabled = !selectable(a);
          // What the server's check said, for an agent that is not simply available: what
          // is missing and what to do about it.
          const why = reason !== null ? (a.probe?.message ?? null) : null;
          // By place in the list, not by the agent's id: an id may hold spaces, which
          // would make it several references.
          const whyId = `${base}-why-${i}`;
          return (
            <li key={a.id}>
              <label
                className={cx(
                  "flex items-center gap-2 rounded px-2 py-1 text-sm",
                  disabled ? "opacity-60" : "cursor-pointer hover:bg-raised",
                  a.id === value && "bg-raised",
                )}
                data-agent-id={a.id}
              >
                <input
                  type="radio"
                  name="agent"
                  value={a.id}
                  checked={a.id === value}
                  disabled={disabled}
                  aria-describedby={why !== null ? whyId : undefined}
                  onChange={() => onChange(a.id)}
                />
                <span className="min-w-0 flex-1 break-words">
                  <Revealed exact breaks text={choiceName(a, agents)} />
                  {reason !== null ? <span className="text-muted"> ({reason})</span> : null}
                </span>
                <OriginBadge origin={a.origin} />
              </label>
              {why !== null ? (
                <p
                  id={whyId}
                  className="break-words px-2 pb-1 pl-8 text-xs text-muted"
                  data-agent-why={a.id}
                >
                  <Revealed text={why} />
                </p>
              ) : null}
            </li>
          );
        })}
      </ul>
    </fieldset>
  );
}
