// PLACEHOLDER agents settings page, to be replaced by work package A8: the configured
// agents and whether each can be used now, from the server feed.

import { useServerView } from "../../common/hooks/app";
import type { SettingsPageProps } from "../../extensions/types";

export function AgentsSettings({ connection }: SettingsPageProps) {
  const view = useServerView();
  if (connection === null) return <p className="text-sm text-muted">Not connected.</p>;
  return (
    <ul className="flex flex-col divide-y divide-line rounded-md border border-line">
      {view.agents.map((a) => (
        <li key={a.id} className="p-3">
          <p className="text-sm font-medium">{a.name}</p>
          <p className="text-xs text-muted">
            {a.id} · {a.availability}
            {a.description !== undefined ? ` · ${a.description}` : ""}
          </p>
        </li>
      ))}
      {view.agents.length === 0 ? <li className="p-3 text-sm text-muted">No agents.</li> : null}
    </ul>
  );
}
