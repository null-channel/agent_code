// The settings pages the frame owns: the servers this browser knows, and appearance.
// Features add their own pages through `Feature.settings`.

import { useState } from "react";
import { Button } from "../../common/components/Button";
import { useApp, useStore } from "../../common/hooks/app";
import { useWording } from "../../common/host";
import type { SettingsPage } from "../../extensions/types";
import { ServerDialog } from "../connection/ServerDialog";
import { PAGE_SERVER_ID, type SavedServer } from "../connection/servers";
import type { ThemePreference } from "../theme";

function ServersPage() {
  const { servers } = useApp();
  const state = useStore(servers);
  const [editing, setEditing] = useState<SavedServer | null | "new">(null);
  const wording = useWording();
  return (
    <div className="flex flex-col gap-4">
      <p className="text-sm text-muted" data-testid="server-storage">
        {wording.serverStorage} Removing a server forgets its token here; revoke the token on the
        server to stop it working everywhere.
      </p>
      <ul className="flex flex-col divide-y divide-line rounded-md border border-line">
        {state.servers.map((s) => (
          <li key={s.id} className="flex flex-wrap items-center gap-2 p-3">
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm font-medium">
                {s.name}
                {s.id === state.currentId ? (
                  <span className="ml-2 rounded bg-raised px-1.5 py-0.5 text-xs text-muted">
                    current
                  </span>
                ) : null}
              </p>
              <p className="truncate font-mono text-xs text-muted">{s.url}</p>
              <p className="text-xs text-muted">
                {s.id === PAGE_SERVER_ID ? "Served this page · " : ""}
                {!servers.needsToken(s.url)
                  ? "No token needed"
                  : s.token !== undefined
                    ? "Token saved"
                    : "No token"}
              </p>
            </div>
            {s.id !== state.currentId ? (
              <Button size="sm" onClick={() => servers.setCurrent(s.id)}>
                Use
              </Button>
            ) : null}
            {servers.needsToken(s.url) ? (
              <Button size="sm" onClick={() => setEditing(s)}>
                {s.token !== undefined ? "Change token" : "Sign in"}
              </Button>
            ) : null}
            <Button size="sm" variant="ghost" onClick={() => servers.remove(s.id)}>
              {s.id === PAGE_SERVER_ID ? "Forget token" : "Remove"}
            </Button>
          </li>
        ))}
        {state.servers.length === 0 ? (
          <li className="p-3 text-sm text-muted">No servers yet.</li>
        ) : null}
      </ul>
      <div>
        <Button variant="primary" icon="plus" onClick={() => setEditing("new")}>
          Add server
        </Button>
      </div>
      <ServerDialog
        open={editing !== null}
        onClose={() => setEditing(null)}
        server={editing === "new" ? null : editing}
      />
    </div>
  );
}

function AppearancePage() {
  const { theme } = useApp();
  const state = useStore(theme);
  const choices: [ThemePreference, string][] = [
    ["system", "Follow the system"],
    ["light", "Light"],
    ["dark", "Dark"],
  ];
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-2 text-sm font-medium">Theme</legend>
      {choices.map(([value, label]) => (
        <label key={value} className="inline-flex items-center gap-2 text-sm">
          <input
            type="radio"
            name="theme"
            value={value}
            checked={state.preference === value}
            onChange={() => theme.set(value)}
          />
          {label}
        </label>
      ))}
    </fieldset>
  );
}

export const BUILTIN_SETTINGS: readonly SettingsPage[] = [
  { id: "servers", title: "Servers", order: 0, component: ServersPage },
  { id: "appearance", title: "Appearance", order: 10, component: AppearancePage },
];
