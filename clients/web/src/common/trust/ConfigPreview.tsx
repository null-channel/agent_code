// What a project's own files define, as `project/config` describes it: the problems first
// (some are settings that change what runs without being shown as a command line), then
// the files, each agent with its driver and the command line it would run, and each MCP
// server with its command or URL, with what each replaces. The permission rules come right
// after the problems, allow rules first (Rules.tsx); each agent's own rules and a warning
// for a default permission mode that does not ask are under the agent (AgentRules.tsx).
//
// Everything here comes from files in the repository, so every value is drawn exactly:
// in character order, hidden characters, line breaks and tabs marked (`Revealed exact
// breaks`). Each argument of a command line is its own numbered entry, so where one ends and
// the next begins is plain.
// Nothing is folded away: the surrounding box scrolls.

import type {
  ProjectConfigAgent,
  ProjectConfigMcpServer,
  ProjectConfigResult,
} from "@agentcode/protocol";
import type { ReactNode } from "react";
import { Icon } from "../icons/icons";
import { Revealed } from "../text/Revealed";
import { AgentModeWarning, AgentRules } from "./AgentRules";
import { Exact } from "./Exact";
import { PermissionRules } from "./Rules";
import { modeAsking, replacesLabel } from "./trust";

export { Exact };

/** A command line, one numbered entry per argument, program first. */
export function CommandLine({
  argv,
  label,
}: {
  readonly argv: readonly string[];
  readonly label: string;
}) {
  if (argv.length === 0) return <p className="text-xs text-muted italic">(an empty command)</p>;
  return (
    <ol
      aria-label={label}
      className="flex flex-col gap-0.5 rounded-md border border-line bg-raised p-1.5"
      data-command-line=""
    >
      {argv.map((arg, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: arguments have no identity beyond their place.
        <li key={i} className="flex gap-2">
          <span aria-hidden="true" className="w-5 shrink-0 text-right font-mono text-xs text-muted">
            {i}
          </span>
          <Exact text={arg} className="min-w-0 flex-1" />
        </li>
      ))}
    </ol>
  );
}

function Row({ label, children }: { readonly label: string; readonly children: ReactNode }) {
  return (
    <div className="grid grid-cols-1 gap-0.5 sm:grid-cols-[8rem_1fr] sm:gap-2">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="min-w-0">{children}</dd>
    </div>
  );
}

function Names({ names, label }: { readonly names: readonly string[]; readonly label: string }) {
  return (
    <ul aria-label={label} className="flex flex-wrap gap-1">
      {names.map((n, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: names may repeat.
        <li key={i} className="rounded border border-line bg-raised px-1">
          <Exact text={n} />
        </li>
      ))}
    </ul>
  );
}

/** Every problem: unreadable files, then the server's list. */
export function problemsOf(preview: ProjectConfigResult): { message: string; where: string[] }[] {
  const out: { message: string; where: string[] }[] = [];
  for (const f of preview.files ?? []) {
    if (f.problem !== undefined) out.push({ message: f.problem, where: [f.path] });
  }
  for (const p of preview.problems ?? []) {
    out.push({
      message: p.message,
      where: [p.file, p.key].filter((x): x is string => x !== undefined),
    });
  }
  return out;
}

function Problems({
  preview,
  loaded,
}: {
  readonly preview: ProjectConfigResult;
  readonly loaded: boolean;
}) {
  const list = problemsOf(preview);
  if (list.length === 0) return null;
  return (
    <section
      aria-label="Problems"
      className="flex flex-col gap-2 rounded-md border-2 border-warn bg-warn/10 p-3"
      data-testid="trust-problems"
    >
      <h3 className="flex items-center gap-1.5 text-sm font-semibold text-warn">
        <Icon name="alert" size={16} />
        {list.length === 1 ? "1 problem" : `${list.length} problems`}
        {loaded ? "" : ": read before trusting"}
      </h3>
      <p className="text-xs">
        Some of these are settings that change what runs without being shown as a command line
        below.
      </p>
      <ul className="flex flex-col gap-2">
        {list.map((p, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: problems have no identity beyond their place.
          <li key={i} className="flex flex-col gap-0.5 text-sm">
            <span className="break-words">
              <Revealed exact breaks text={p.message} />
            </span>
            {p.where.length > 0 ? (
              <span className="flex flex-wrap gap-2 text-xs text-muted">
                {p.where.map((w, j) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: as above.
                  <Exact key={j} text={w} />
                ))}
              </span>
            ) : null}
          </li>
        ))}
      </ul>
    </section>
  );
}

function AgentEntry({
  agent,
  loaded,
}: {
  readonly agent: ProjectConfigAgent;
  readonly loaded: boolean;
}) {
  return (
    <li
      className="flex flex-col gap-1.5 rounded-md border border-line p-2"
      data-agent-id={agent.id}
    >
      <div className="flex flex-wrap items-baseline gap-2">
        <span className="text-sm font-semibold">
          <Exact text={agent.id} className="text-sm" />
        </span>
        {agent.replaces !== undefined ? (
          <span className="rounded bg-warn/15 px-1.5 text-xs font-medium text-warn">
            Replaces {replacesLabel(agent.replaces)} with this id
          </span>
        ) : (
          <span className="rounded bg-raised px-1.5 text-xs text-muted">New agent</span>
        )}
        {modeAsking(agent.permission_mode) === "none" ? (
          <span className="rounded bg-warn/15 px-1.5 text-xs font-medium text-warn">
            Will not ask
          </span>
        ) : null}
      </div>
      <AgentModeWarning agent={agent} />
      <dl className="flex flex-col gap-1">
        {agent.name !== undefined ? (
          <Row label="Name">
            <Exact text={agent.name} />
          </Row>
        ) : null}
        <Row label="Driver">
          {agent.driver !== undefined ? (
            <Exact text={agent.driver} />
          ) : (
            <span className="text-xs text-muted">
              {agent.replaces !== undefined
                ? "not named: the driver of the agent it replaces"
                : "not named"}
            </span>
          )}
        </Row>
        <Row label="Runs">
          {agent.command !== undefined ? (
            <CommandLine argv={agent.command} label="Agent command line" />
          ) : (
            <span className="text-xs text-muted">
              no command line of its own: its driver's program
            </span>
          )}
        </Row>
        {(agent.env ?? []).length > 0 ? (
          <Row label="Sets variables">
            <Names names={agent.env ?? []} label="Agent environment variables" />
          </Row>
        ) : null}
        {agent.model !== undefined ? (
          <Row label="Model">
            <Exact text={agent.model} />
          </Row>
        ) : null}
        {agent.permission_mode !== undefined ? (
          <Row label="Permission mode">
            <Exact text={agent.permission_mode} />
          </Row>
        ) : null}
        {(agent.mcp ?? []).length > 0 ? (
          <Row label="MCP servers">
            <Names names={agent.mcp ?? []} label="Agent MCP servers" />
          </Row>
        ) : null}
        {agent.description !== undefined ? (
          <Row label="Description">
            <span className="text-xs break-words">
              <Revealed exact breaks text={agent.description} />
            </span>
          </Row>
        ) : null}
        <Row label="Defined in">
          <Exact text={agent.file} />
        </Row>
      </dl>
      <AgentRules agent={agent} loaded={loaded} />
    </li>
  );
}

function McpEntry({ server }: { readonly server: ProjectConfigMcpServer }) {
  return (
    <li
      className="flex flex-col gap-1.5 rounded-md border border-line p-2"
      data-mcp-name={server.name}
    >
      <div className="flex flex-wrap items-baseline gap-2">
        <Exact text={server.name} className="text-sm font-semibold" />
        <span className="rounded bg-raised px-1.5 text-xs text-muted">
          <Exact text={server.transport} />
        </span>
        {server.replaces === true ? (
          <span className="rounded bg-warn/15 px-1.5 text-xs font-medium text-warn">
            Replaces your MCP server of the same name
          </span>
        ) : null}
      </div>
      <dl className="flex flex-col gap-1">
        {server.command !== undefined ? (
          <Row label="Runs">
            <CommandLine argv={server.command} label="MCP server command line" />
          </Row>
        ) : null}
        {server.cwd !== undefined ? (
          <Row label="In directory">
            <Exact text={server.cwd} />
          </Row>
        ) : null}
        {server.url !== undefined ? (
          <Row label="Connects to">
            <Exact text={server.url} />
          </Row>
        ) : null}
        {server.command === undefined && server.url === undefined ? (
          <Row label="Runs">
            <span className="text-xs text-muted">nothing shown for this transport</span>
          </Row>
        ) : null}
        {(server.env ?? []).length > 0 ? (
          <Row label="Sets variables">
            <Names names={server.env ?? []} label="MCP server environment variables" />
          </Row>
        ) : null}
        {(server.headers ?? []).length > 0 ? (
          <Row label="Sends headers">
            <Names names={server.headers ?? []} label="MCP server headers" />
          </Row>
        ) : null}
        <Row label="Defined in">
          <Exact text={server.file} />
        </Row>
      </dl>
    </li>
  );
}

function Section({
  title,
  count,
  empty,
  children,
}: {
  readonly title: string;
  readonly count: number;
  readonly empty: string;
  readonly children: ReactNode;
}) {
  return (
    <section aria-label={title} className="flex flex-col gap-2">
      <h3 className="text-sm font-semibold">
        {title} <span className="font-normal text-muted">({count})</span>
      </h3>
      {count === 0 ? <p className="text-xs text-muted">{empty}</p> : children}
    </section>
  );
}

/** The whole preview. Values of variables and headers are never sent; only their names are shown. */
export function ConfigPreview({
  preview,
  loaded = false,
}: {
  readonly preview: ProjectConfigResult;
  /** Shown as what a trusted project loads, not as what trusting would load. */
  readonly loaded?: boolean;
}) {
  const files = preview.files ?? [];
  const agents = preview.agents ?? [];
  const mcp = preview.mcp_servers ?? [];
  return (
    <div className="flex flex-col gap-4" data-testid="config-preview">
      <Problems preview={preview} loaded={loaded} />
      <PermissionRules preview={preview} loaded={loaded} />
      <Section title="Files" count={files.length} empty="No configuration files.">
        <ul className="flex flex-col gap-1">
          {files.map((f) => (
            <li key={f.path} className="flex flex-wrap items-baseline gap-2">
              <Exact text={f.path} />
              <span className="text-xs text-muted">
                {f.kind === "config" ? "configuration" : f.kind === "agent" ? "agent file" : f.kind}
              </span>
              {f.problem !== undefined ? (
                <span className="text-xs font-medium text-warn">cannot be read: not loaded</span>
              ) : null}
            </li>
          ))}
        </ul>
      </Section>
      <Section title="Agents" count={agents.length} empty="No agents.">
        <ul className="flex flex-col gap-2">
          {agents.map((a) => (
            <AgentEntry key={`${a.file}\u0000${a.id}`} agent={a} loaded={loaded} />
          ))}
        </ul>
      </Section>
      <Section title="MCP servers" count={mcp.length} empty="No MCP servers.">
        <ul className="flex flex-col gap-2">
          {mcp.map((m) => (
            <McpEntry key={`${m.file}\u0000${m.name}`} server={m} />
          ))}
        </ul>
      </Section>
      <p className="text-xs text-muted">
        Values of environment variables and headers are not shown; only their names.
      </p>
    </div>
  );
}
