// A project's permission rules (`[permissions] rules` in its configuration file), as the
// trust dialog and the project page show them: allow rules first, under a heading that says
// plainly an agent acts on them without asking, then ask and deny rules. Each rule's action
// and resource are drawn exactly (hidden characters marked, in character order). Also the
// one-line count at the top of the trust dialog.

import type { ProjectConfigResult, ProjectConfigRule } from "@agentcode/protocol";
import { cx } from "../components/cx";
import { Icon } from "../icons/icons";
import { Exact } from "./Exact";
import { plural, previewCounts, rulesByEffect } from "./trust";

const ACTION_WORDS: Readonly<Record<string, string>> = {
  read: "reading files",
  edit: "creating or changing files",
  execute: "running commands",
  fetch: "fetching URLs",
  mcp: "calling MCP tools",
  task: "running a subagent",
};

const EFFECT_WORDS: Readonly<Record<string, string>> = {
  allow: "allow",
  ask: "ask",
  deny: "deny",
};

function RuleEntry({ rule }: { readonly rule: ProjectConfigRule }) {
  const words = ACTION_WORDS[rule.action];
  const effect = EFFECT_WORDS[rule.effect];
  return (
    <li
      className="flex flex-col gap-0.5 rounded-md border border-line bg-surface p-2"
      data-rule-effect={rule.effect}
    >
      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
        <span
          className={cx(
            "rounded px-1.5 text-xs font-medium",
            rule.effect === "allow" ? "bg-warn/15 text-warn" : "bg-raised text-muted",
          )}
        >
          {effect ?? <Exact text={rule.effect} />}
        </span>
        <Exact text={rule.action} className="font-semibold" />
        {words !== undefined ? <span className="text-xs text-muted">({words})</span> : null}
      </div>
      <dl className="grid grid-cols-1 items-baseline gap-0.5 sm:grid-cols-[6rem_1fr] sm:gap-x-2">
        <dt className="text-xs text-muted">Resource</dt>
        <dd className="min-w-0">
          <Exact text={rule.resource} />
        </dd>
        <dt className="text-xs text-muted">Set in</dt>
        <dd className="min-w-0">
          <Exact text={rule.file} className="text-muted" />
        </dd>
      </dl>
    </li>
  );
}

/** The permission rules of a preview. Renders a quiet line when there are none. */
export function PermissionRules({
  preview,
  loaded = false,
}: {
  readonly preview: ProjectConfigResult;
  /** Shown as rules a trusted project applies now, not as what trusting would apply. */
  readonly loaded?: boolean;
}) {
  const { allow, other } = rulesByEffect(preview);
  const withRules = previewCounts(preview).agentsWithRules;
  const agentRules =
    withRules > 0 ? (
      <p
        className="flex items-start gap-1.5 rounded-md border border-warn bg-warn/10 p-2 text-xs"
        data-testid="trust-agent-rules"
      >
        <Icon name="alert" size={14} className="mt-0.5 shrink-0 text-warn" />
        <span>
          {withRules === 1 ? "1 agent carries" : `${withRules} agents carry`} permission rules of
          its own, in its definition (marked under Agents below). They are not listed here and may
          allow actions without asking you too.
        </span>
      </p>
    ) : null;
  if (allow.length === 0 && other.length === 0) {
    return (
      <section aria-label="Permission rules" className="flex flex-col gap-1">
        <h3 className="text-sm font-semibold">
          Permission rules <span className="font-normal text-muted">(0)</span>
        </h3>
        <p className="text-xs text-muted">
          {withRules > 0
            ? "The configuration file sets no permission rules."
            : "No permission rules."}
        </p>
        {agentRules}
      </section>
    );
  }
  return (
    <>
      {agentRules}
      {allow.length > 0 ? (
        <section
          aria-label="Allow rules"
          className="flex flex-col gap-2 rounded-md border-2 border-warn bg-warn/10 p-3"
          data-testid="trust-allow-rules"
        >
          <h3 className="flex items-start gap-1.5 text-sm font-semibold text-warn">
            <Icon name="alert" size={16} className="mt-0.5 shrink-0" />
            <span>
              {plural(allow.length, "allow rule")}:{" "}
              {loaded
                ? "agents do these without asking you"
                : "these let an agent act without asking you"}
            </span>
          </h3>
          <p className="text-xs">
            {loaded ? "In" : "Once the project is trusted, in"} every session in this project on an
            agent whose driver enforces permission rules, an action these match goes ahead without a
            question to you.
          </p>
          <ul className="flex flex-col gap-1.5">
            {allow.map((r, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: rules may repeat; their place is their identity.
              <RuleEntry key={i} rule={r} />
            ))}
          </ul>
        </section>
      ) : null}
      {other.length > 0 ? (
        <section aria-label="Ask and deny rules" className="flex flex-col gap-2">
          <h3 className="text-sm font-semibold">
            Ask and deny rules <span className="font-normal text-muted">({other.length})</span>
          </h3>
          <p className="text-xs text-muted">
            An action these match is asked about or refused, as each rule says.
          </p>
          <ul className="flex flex-col gap-1.5">
            {other.map((r, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: as above.
              <RuleEntry key={i} rule={r} />
            ))}
          </ul>
        </section>
      ) : null}
    </>
  );
}

/** One line at the top of the trust dialog: what the preview defines, counted. */
export function PreviewSummary({ preview }: { readonly preview: ProjectConfigResult }) {
  const c = previewCounts(preview);
  const items: { text: string; warn: boolean; key: string }[] = [
    { key: "agents", text: plural(c.agents, "agent"), warn: false },
    { key: "commands", text: plural(c.commands, "command"), warn: c.commands > 0 },
    { key: "mcp", text: plural(c.mcpServers, "MCP server"), warn: false },
    { key: "allow", text: plural(c.allowRules, "allow rule"), warn: c.allowRules > 0 },
    ...(c.agentsWithRules > 0
      ? [
          {
            key: "agent-rules",
            text: `${plural(c.agentsWithRules, "agent")} with rules of ${c.agentsWithRules === 1 ? "its" : "their"} own`,
            warn: true,
          },
        ]
      : []),
    { key: "problems", text: plural(c.problems, "problem"), warn: c.problems > 0 },
  ];
  return (
    <ul aria-label="Summary" className="flex flex-wrap gap-1.5 text-xs" data-testid="trust-summary">
      {items.map((it) => (
        <li
          key={it.key}
          className={cx(
            "rounded border px-1.5 py-0.5",
            it.warn ? "border-warn bg-warn/10 font-medium text-warn" : "border-line text-muted",
          )}
          data-count={it.key}
        >
          {it.text}
        </li>
      ))}
    </ul>
  );
}
