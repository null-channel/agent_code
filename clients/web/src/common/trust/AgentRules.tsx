// What one project agent may do without asking, as the trust dialog and the project page
// show it under the agent: a warning when its default permission mode does not ask (full
// access, auto) or is one this app does not know, then its own permission rules grouped as
// the project's are (allow first, marked as acting without asking; then ask and deny; then
// effects this app does not know). An older server says only that the agent carries rules
// (`permission_rules`) without listing them, and a newer one leaves out rules it cannot read
// (`rules_incomplete`): then it says so and names the agent's file.

import type { ProjectConfigAgent } from "@agentcode/protocol";
import { Icon } from "../icons/icons";
import { Exact } from "./Exact";
import { RuleGroupsView } from "./Rules";
import { groupRules, hasUnlistedRules, modeAsking, plural } from "./trust";

/** The warning for an agent whose default permission mode does not ask, or is unknown. */
export function AgentModeWarning({ agent }: { readonly agent: ProjectConfigAgent }) {
  const mode = agent.permission_mode;
  const asking = modeAsking(mode);
  if (asking === "asks" || mode === undefined) return null;
  return (
    <p
      role="note"
      className="flex items-start gap-1.5 rounded-md border-2 border-warn bg-warn/10 p-2 text-sm"
      data-testid="agent-mode-warning"
      data-mode-asking={asking}
    >
      <Icon name="alert" size={16} className="mt-0.5 shrink-0 text-warn" />
      <span>
        {mode === "full_access" ? (
          <>
            <strong>Will not ask.</strong> It defaults to full access: it acts without asking you,
            whatever the rules say.
          </>
        ) : mode === "auto" ? (
          <>
            <strong>Will not ask.</strong> It defaults to auto: its own harness decides what it does
            without asking you.
          </>
        ) : (
          <>
            <strong>May not ask.</strong> It defaults to <Exact text={mode} />, a permission mode
            this app does not know: what it lets the agent do without asking is up to its driver.
          </>
        )}
      </span>
    </p>
  );
}

/** The agent's own permission rules, or why they cannot be listed. Null when it has none. */
export function AgentRules({
  agent,
  loaded,
}: {
  readonly agent: ProjectConfigAgent;
  readonly loaded: boolean;
}) {
  const rules = agent.rules ?? [];
  const incomplete = agent.rules_incomplete === true;
  if (rules.length === 0 && hasUnlistedRules(agent)) {
    return (
      <div
        className="flex flex-col gap-1 rounded-md border-2 border-warn bg-warn/10 p-2 text-xs"
        data-testid="agent-rules-unlisted"
      >
        <p className="flex items-start gap-1.5 text-sm font-semibold text-warn">
          <Icon name="alert" size={16} className="mt-0.5 shrink-0" />
          <span>It carries permission rules of its own that cannot be listed here</span>
        </p>
        <p>
          {incomplete
            ? "The server could not read them (see the problems), so none is listed."
            : "This server says only that the agent has rules, not which."}{" "}
          They may let it act without asking you. Read them in its file:
        </p>
        <Exact text={agent.file} />
      </div>
    );
  }
  if (rules.length === 0) return null;
  return (
    <section
      aria-label="This agent's own permission rules"
      className="flex flex-col gap-2 border-l-2 border-line pl-2"
      data-testid="agent-rules"
    >
      <h4 className="text-sm font-semibold">
        Its own permission rules{" "}
        <span className="font-normal text-muted">
          ({incomplete ? `${rules.length} listed, not all` : rules.length})
        </span>
      </h4>
      {incomplete ? (
        <div
          className="flex flex-col gap-1 rounded-md border-2 border-warn bg-warn/10 p-2 text-xs"
          data-testid="agent-rules-incomplete"
        >
          <p className="flex items-start gap-1.5 text-sm font-semibold text-warn">
            <Icon name="alert" size={16} className="mt-0.5 shrink-0" />
            <span>Not all of its rules are listed</span>
          </p>
          <p>
            {plural(rules.length, "rule")} listed below, and more that the server could not read
            (see the problems). Those may let it act without asking you too. The numbers count only
            the listed rules. Read them in its file:
          </p>
          <Exact text={agent.file} />
        </div>
      ) : (
        <p className="text-xs text-muted">
          {plural(rules.length, "rule")}, all listed below, numbered in the order the agent gives
          them: the last rule that matches decides.
        </p>
      )}
      <RuleGroupsView
        groups={groupRules(rules)}
        level={4}
        allowHeading="this agent may do these without asking you"
        allowText={`${loaded ? "In" : "Once the project is trusted, in"} sessions on this agent, an action these match goes ahead without a question to you.`}
        labels={{
          allow: "This agent's allow rules",
          askDeny: "This agent's ask and deny rules",
          unknown: "This agent's rules with an unknown effect",
        }}
        testIds={{
          allow: "agent-allow-rules",
          askDeny: "agent-other-rules",
          unknown: "agent-unknown-rules",
        }}
      />
    </section>
  );
}
