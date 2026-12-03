// Permission rules as the trust dialog and the project page show them: a project's own
// (`[permissions] rules` in its configuration file) and, under each agent, the agent's own
// (AgentRules.tsx). Allow rules come first, under a heading that says plainly an agent acts
// on them without asking, then ask and deny rules, then rules with an effect this app does
// not know, which are never shown as harmless. Each rule carries its number in its list
// (the last rule that matches decides, so a later allow undoes an earlier deny), and its
// action and resource are drawn exactly (hidden characters marked, in character order).
// Nothing is folded away: the dialog or the page scrolls. Also the line of counts at the
// top of the trust dialog.

import type { ProjectConfigResult } from "@agentcode/protocol";
import type { ReactNode } from "react";
import { cx } from "../components/cx";
import { Icon } from "../icons/icons";
import { Exact } from "./Exact";
import {
  hasUnlistedRules,
  type NumberedRule,
  plural,
  previewCounts,
  type RuleGroups,
  rulesByEffect,
  wordFor,
} from "./trust";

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

function RuleEntry({ numbered }: { readonly numbered: NumberedRule }) {
  const { n, rule } = numbered;
  const words = wordFor(ACTION_WORDS, rule.action);
  const effect = wordFor(EFFECT_WORDS, rule.effect);
  return (
    <li
      className="flex flex-col gap-0.5 rounded-md border border-line bg-surface p-2"
      data-rule-effect={rule.effect}
      data-rule-number={n}
    >
      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
        <span className="font-mono text-xs text-muted" title={`Rule ${n} in its list`}>
          #{n}
        </span>
        <span
          className={cx(
            "rounded px-1.5 text-xs font-medium",
            effect === undefined || rule.effect === "allow"
              ? "bg-warn/15 text-warn"
              : "bg-raised text-muted",
          )}
        >
          {effect ?? (
            <>
              unknown effect: <Exact text={rule.effect} />
            </>
          )}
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

function RuleList({ rules }: { readonly rules: readonly NumberedRule[] }) {
  return (
    <ul className="flex flex-col gap-1.5">
      {rules.map((r) => (
        <RuleEntry key={r.n} numbered={r} />
      ))}
    </ul>
  );
}

function Heading({ level, children }: { readonly level: 3 | 4; readonly children: ReactNode }) {
  const H = level === 3 ? "h3" : "h4";
  return <H className="flex items-start gap-1.5 text-sm font-semibold">{children}</H>;
}

/**
 * One list of rules, grouped: allow rules in a marked box, then ask and deny rules, then
 * rules with an effect this app does not know in a marked box of their own.
 */
export function RuleGroupsView({
  groups,
  level,
  allowHeading,
  allowText,
  labels,
  testIds,
}: {
  readonly groups: RuleGroups;
  readonly level: 3 | 4;
  /** After "N allow rules: ". */
  readonly allowHeading: string;
  readonly allowText: string;
  /** Accessible names of the three groups. */
  readonly labels: { allow: string; askDeny: string; unknown: string };
  readonly testIds: { allow: string; askDeny: string; unknown: string };
}) {
  const { allow, askDeny, unknown } = groups;
  return (
    <>
      {allow.length > 0 ? (
        <section
          aria-label={labels.allow}
          className="flex flex-col gap-2 rounded-md border-2 border-warn bg-warn/10 p-3"
          data-testid={testIds.allow}
        >
          <Heading level={level}>
            <Icon name="alert" size={16} className="mt-0.5 shrink-0 text-warn" />
            <span className="text-warn">
              {plural(allow.length, "allow rule")}: {allowHeading}
            </span>
          </Heading>
          <p className="text-xs">{allowText}</p>
          <RuleList rules={allow} />
        </section>
      ) : null}
      {askDeny.length > 0 ? (
        <section
          aria-label={labels.askDeny}
          className="flex flex-col gap-2"
          data-testid={testIds.askDeny}
        >
          <Heading level={level}>
            <span>
              Ask and deny rules <span className="font-normal text-muted">({askDeny.length})</span>
            </span>
          </Heading>
          <p className="text-xs text-muted">
            An action these match is asked about or refused, as each rule says, unless a later rule
            in the same list matches it too.
          </p>
          <RuleList rules={askDeny} />
        </section>
      ) : null}
      {unknown.length > 0 ? (
        <section
          aria-label={labels.unknown}
          className="flex flex-col gap-2 rounded-md border-2 border-warn bg-warn/10 p-3"
          data-testid={testIds.unknown}
        >
          <Heading level={level}>
            <Icon name="alert" size={16} className="mt-0.5 shrink-0 text-warn" />
            <span className="text-warn">
              {plural(unknown.length, "rule")} with an effect this app does not know
            </span>
          </Heading>
          <p className="text-xs">
            This app cannot say what these decide. Do not take them as harmless: they may let an
            agent act without asking you.
          </p>
          <RuleList rules={unknown} />
        </section>
      ) : null}
    </>
  );
}

/** Where the agents' own rules are, and the agents whose rules an older server cannot list. */
function AgentRulesNotice({ preview }: { readonly preview: ProjectConfigResult }) {
  const c = previewCounts(preview);
  const listed = (preview.agents ?? []).filter((a) => (a.rules ?? []).length > 0).length;
  const unlisted = (preview.agents ?? []).filter(hasUnlistedRules);
  return (
    <>
      {listed > 0 ? (
        <p
          className={cx(
            "flex items-start gap-1.5 rounded-md border p-2 text-xs",
            c.agentAllowRules > 0 ? "border-warn bg-warn/10" : "border-line",
          )}
          data-testid="trust-agent-rules"
        >
          <Icon name="alert" size={14} className="mt-0.5 shrink-0 text-warn" />
          <span>
            {listed === 1 ? "1 agent carries" : `${listed} agents carry`} permission rules of{" "}
            {listed === 1 ? "its" : "their"} own, with {plural(c.agentAllowRules, "allow rule")}{" "}
            that {c.agentAllowRules === 1 ? "lets" : "let"} an agent act without asking you. They
            are listed under each agent below.
          </span>
        </p>
      ) : null}
      {unlisted.length > 0 ? (
        <div
          className="flex flex-col gap-1 rounded-md border border-warn bg-warn/10 p-2 text-xs"
          data-testid="trust-agent-rules-unlisted"
        >
          <p className="flex items-start gap-1.5">
            <Icon name="alert" size={14} className="mt-0.5 shrink-0 text-warn" />
            <span>
              {unlisted.length === 1 ? "1 agent carries" : `${unlisted.length} agents carry`}{" "}
              permission rules of {unlisted.length === 1 ? "its" : "their"} own that this server
              does not list. They may allow actions without asking you too. Read them in{" "}
              {unlisted.length === 1 ? "its file" : "their files"}:
            </span>
          </p>
          <ul className="flex flex-col gap-0.5 pl-5">
            {unlisted.map((a, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: files may repeat.
              <li key={i}>
                <Exact text={a.file} />
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </>
  );
}

/** The project's own permission rules, and where its agents' rules are. */
export function PermissionRules({
  preview,
  loaded = false,
}: {
  readonly preview: ProjectConfigResult;
  /** Shown as rules a trusted project applies now, not as what trusting would apply. */
  readonly loaded?: boolean;
}) {
  const groups = rulesByEffect(preview);
  const none = groups.allow.length + groups.askDeny.length + groups.unknown.length === 0;
  const anyAgentRules = (preview.agents ?? []).some(
    (a) => a.permission_rules === true || (a.rules ?? []).length > 0,
  );
  if (none) {
    return (
      <section aria-label="Permission rules" className="flex flex-col gap-1">
        <h3 className="text-sm font-semibold">
          Permission rules <span className="font-normal text-muted">(0)</span>
        </h3>
        <p className="text-xs text-muted">
          {anyAgentRules
            ? "The configuration file sets no permission rules."
            : "No permission rules."}
        </p>
        <AgentRulesNotice preview={preview} />
      </section>
    );
  }
  return (
    <>
      <AgentRulesNotice preview={preview} />
      <p className="text-xs text-muted">
        The project's own permission rules, numbered in file order: the last rule that matches
        decides.
      </p>
      <RuleGroupsView
        groups={groups}
        level={3}
        allowHeading={
          loaded
            ? "agents do these without asking you"
            : "these let an agent act without asking you"
        }
        allowText={`${loaded ? "In" : "Once the project is trusted, in"} every session in this project on an agent whose driver enforces permission rules, an action these match goes ahead without a question to you.`}
        labels={{
          allow: "Allow rules",
          askDeny: "Ask and deny rules",
          unknown: "Rules with an unknown effect",
        }}
        testIds={{
          allow: "trust-allow-rules",
          askDeny: "trust-other-rules",
          unknown: "trust-unknown-rules",
        }}
      />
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
    {
      key: "allow",
      text: `${plural(c.allowRules, "allow rule")} that ${c.allowRules === 1 ? "acts" : "act"} without asking (${c.projectAllowRules} in the project's own rules, ${c.agentAllowRules} in its agents' own rules)`,
      warn: c.allowRules > 0,
    },
    {
      key: "not-asking",
      text: `${plural(c.agentsNotAsking, "agent")} ${c.agentsNotAsking === 1 ? "defaults" : "default"} to full access or auto and will not ask`,
      warn: c.agentsNotAsking > 0,
    },
    ...(c.agentsUnknownMode > 0
      ? [
          {
            key: "unknown-mode",
            text: `${plural(c.agentsUnknownMode, "agent")} with a permission mode this app does not know`,
            warn: true,
          },
        ]
      : []),
    ...(c.unknownEffectRules > 0
      ? [
          {
            key: "unknown-effect",
            text: `${plural(c.unknownEffectRules, "rule")} with an effect this app does not know`,
            warn: true,
          },
        ]
      : []),
    ...(c.agentsWithUnlistedRules > 0
      ? [
          {
            key: "agent-rules",
            text: `${plural(c.agentsWithUnlistedRules, "agent")} with rules of ${c.agentsWithUnlistedRules === 1 ? "its" : "their"} own that cannot be listed`,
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
