// Settings, Agents: each configured agent's state as the server reports it, what it can do
// (from its capabilities), a button to check it again (`agent/probe`), and a clear note
// when an agent file's permission rules are not enforced by its driver.

import type { AgentInfo } from "@agentcode/protocol";
import { useState } from "react";
import { Button, cx, hasScope, Link, Markdown, RelativeTime, useServerView } from "../../../common";
import { activateAttrs } from "../../../common/hooks/keys";
import type { ConnectionInfo, SettingsPageProps } from "../../../extensions/types";
import { MODEL_SETTINGS_PATH } from "../local-models/model";
import { ErrorLine, Muted } from "../shared/ui";
import {
  availabilityLabel,
  availabilityTone,
  flagLines,
  levelLines,
  modesLine,
} from "./capabilities";
import { ROW_FOCUS, SettingRow, settingRowAttrs, useSettingRows } from "./rows";

/** The newer of two descriptions of one agent, by when each was probed. */
function newer(a: AgentInfo, b: AgentInfo | undefined): AgentInfo {
  if (b === undefined) return a;
  const ta = a.probed_at !== undefined ? Date.parse(a.probed_at) : 0;
  const tb = b.probed_at !== undefined ? Date.parse(b.probed_at) : 0;
  return tb > ta ? b : a;
}

export function AgentsPage({ connection }: SettingsPageProps) {
  useSettingRows();
  if (connection === null) return <Muted>Not connected.</Muted>;
  // Keyed by server: a probe answered by one server is never shown for another's agent.
  return <Agents key={connection.server.server.id} connection={connection} />;
}

function Agents({ connection }: { readonly connection: ConnectionInfo }) {
  const server = useServerView();
  const [probed, setProbed] = useState<Readonly<Record<string, AgentInfo>>>({});
  return (
    <div className="flex flex-col gap-3">
      <p className="text-sm text-muted">
        The agents this server can run, as it last checked them. What each one can do comes from its
        driver; how much usage and cost it reports decides what the usage pages can show.
      </p>
      {hasScope(connection.scopes, "admin") && (
        <SettingRow id="manage-model-servers">
          <Link
            {...activateAttrs}
            to={MODEL_SETTINGS_PATH}
            className="text-sm font-medium text-accent underline underline-offset-2"
          >
            Manage model servers and model-backed agents
          </Link>
        </SettingRow>
      )}
      <ul className="flex flex-col gap-3">
        {server.agents.map((a) => (
          <AgentCard
            key={a.id}
            agent={newer(a, probed[a.id])}
            onProbed={(fresh) => setProbed((p) => ({ ...p, [fresh.id]: fresh }))}
            probe={() => connection.call("agent/probe", { agent_id: a.id })}
          />
        ))}
      </ul>
      {server.agents.length === 0 ? <Muted>No agents are configured.</Muted> : null}
    </div>
  );
}

function AgentCard({
  agent,
  probe,
  onProbed,
}: {
  readonly agent: AgentInfo;
  readonly probe: () => Promise<{ agent: AgentInfo }>;
  readonly onProbed: (a: AgentInfo) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const caps = agent.probe?.capabilities ?? agent.capabilities;
  const flags = flagLines(caps);
  // Before the first check the server knows nothing of what the agent can do, and its empty
  // capabilities would read as "cannot".
  const checked = agent.probe !== undefined || agent.probed_at !== undefined;
  const check = () => {
    setBusy(true);
    setError(null);
    probe().then(
      (r) => {
        onProbed(r.agent);
        setBusy(false);
      },
      (e: unknown) => {
        setError(e);
        setBusy(false);
      },
    );
  };

  return (
    <li
      aria-label={agent.name}
      data-agent={agent.id}
      className={cx("flex flex-col gap-2 border border-line p-3", ROW_FOCUS)}
      {...settingRowAttrs(`agent:${agent.id}`, agent.id)}
    >
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="text-sm font-semibold">{agent.name}</h3>
        <span className="font-mono text-xs text-muted">{agent.id}</span>
        <span
          data-availability={agent.availability}
          className={cx("text-xs font-medium", availabilityTone(agent.availability))}
        >
          {availabilityLabel(agent.availability)}
        </span>
        <span className="flex-1" />
        <Button size="sm" icon="refresh" disabled={busy} onClick={check} {...activateAttrs}>
          {busy ? "Checking…" : "Check again"}
        </Button>
      </div>
      {agent.description !== undefined ? (
        <div className="text-sm">
          <Markdown text={agent.description} />
        </div>
      ) : null}
      {agent.probe?.message !== undefined ? (
        <div className="rounded-md bg-raised p-2 text-sm">
          <Markdown text={agent.probe.message} />
        </div>
      ) : null}
      {error !== null ? <ErrorLine error={error} /> : null}
      <dl className="grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-xs">
        <dt className="text-muted">Driver</dt>
        <dd className="font-mono">{agent.driver}</dd>
        <dt className="text-muted">Version</dt>
        <dd>{agent.probe?.version ?? "—"}</dd>
        <dt className="text-muted">Signed in</dt>
        <dd>
          {agent.probe?.authenticated === undefined
            ? "Cannot tell"
            : agent.probe.authenticated
              ? "Yes"
              : "No"}
        </dd>
        <dt className="text-muted">Last checked</dt>
        <dd>{agent.probed_at !== undefined ? <RelativeTime ts={agent.probed_at} /> : "Never"}</dd>
        {checked ? (
          <>
            {levelLines(caps).map(([name, line]) => (
              <div key={name} className="contents">
                <dt className="text-muted">{name}</dt>
                <dd>{line}</dd>
              </div>
            ))}
            <dt className="text-muted">Permission modes</dt>
            <dd>{modesLine(caps)}</dd>
            <dt className="text-muted">Also</dt>
            <dd>{flags.length > 0 ? flags.join(" · ") : "—"}</dd>
          </>
        ) : (
          <>
            <dt className="text-muted">What it can do</dt>
            <dd data-capabilities="unknown">Not known until the agent has been checked.</dd>
          </>
        )}
      </dl>
      {agent.permission_rules_enforced === false ? (
        <p
          role="note"
          data-rules="not-enforced"
          className="rounded-md border border-warn p-2 text-sm text-warn"
        >
          This agent file's permission rules are not enforced by its driver. The agent's own harness
          decides what needs asking, through its permission modes; the rules in the file are
          ignored.
        </p>
      ) : null}
      {agent.permission_rules_enforced === true ? (
        <p data-rules="enforced" className="text-xs text-muted">
          This agent file's permission rules are enforced.
        </p>
      ) : null}
    </li>
  );
}
