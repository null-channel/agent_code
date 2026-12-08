// The settings pages the frame owns: Connection (which server this window talks to, among
// the ones this browser knows, and how that connection is doing), the computers the server
// relays (`computers.tsx`), and appearance. Features add their own pages through
// `Feature.settings`.

import { useState } from "react";
import { Button } from "../../common/components/Button";
import { ControlRow } from "../../common/components/ControlRow";
import { Dialog } from "../../common/components/Dialog";
import { useApp, useConnectionStatus, useStore } from "../../common/hooks/app";
import { useWording } from "../../common/host";
import type { SettingsPage } from "../../extensions/types";
import { describeStatus } from "../connection/ConnectionStatus";
import { ServerDialog } from "../connection/ServerDialog";
import { PAGE_SERVER_ID, type SavedServer } from "../connection/servers";
import type { SidebarSide } from "../layout";
import type { ThemePreference } from "../theme";
import { COMPUTERS_PAGE } from "./computers";

/** How the window's connection is doing, in words, coloured by its state. */
function ConnectionState({ name }: { readonly name: string }) {
  const status = useConnectionStatus();
  const description = describeStatus(status, name);
  return (
    <p
      className="ac-server-identity truncate text-xs"
      data-state={status.state}
      data-testid="connection-state"
      title={description}
    >
      <span className="ac-server-name">{description}</span>
    </p>
  );
}

function ServersPage() {
  const { servers } = useApp();
  const state = useStore(servers);
  const [editing, setEditing] = useState<SavedServer | null | "new">(null);
  // The server whose removal (or token's removal) is being confirmed.
  const [removing, setRemoving] = useState<SavedServer | null>(null);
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
              {s.id === state.currentId ? <ConnectionState name={s.name} /> : null}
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
              <ControlRow id={`use:${s.id}`} copy={s.url}>
                <Button size="sm" onClick={() => servers.setCurrent(s.id)}>
                  Use
                </Button>
              </ControlRow>
            ) : null}
            {servers.needsToken(s.url) ? (
              <ControlRow id={`token:${s.id}`} copy={s.url}>
                <Button size="sm" onClick={() => setEditing(s)}>
                  {s.token !== undefined ? "Change token" : "Sign in"}
                </Button>
              </ControlRow>
            ) : null}
            <ControlRow id={`remove:${s.id}`} copy={s.url}>
              <Button size="sm" variant="ghost" onClick={() => setRemoving(s)}>
                {s.id === PAGE_SERVER_ID ? "Forget token" : "Remove"}
              </Button>
            </ControlRow>
          </li>
        ))}
        {state.servers.length === 0 ? (
          <li className="p-3 text-sm text-muted">No servers yet.</li>
        ) : null}
      </ul>
      <ControlRow id="add-server">
        <Button variant="primary" icon="plus" onClick={() => setEditing("new")}>
          Add server
        </Button>
      </ControlRow>
      <RemoveServerDialog
        server={removing}
        onCancel={() => setRemoving(null)}
        onConfirm={(s) => {
          setRemoving(null);
          servers.remove(s.id);
        }}
      />
      <ServerDialog
        open={editing !== null}
        onClose={() => setEditing(null)}
        server={editing === "new" ? null : editing}
      />
    </div>
  );
}

/**
 * Asks before a saved server is removed, or the page's own server's token forgotten: neither
 * can be undone here (the token would have to be entered again). Cancel has the focus.
 */
function RemoveServerDialog({
  server,
  onCancel,
  onConfirm,
}: {
  readonly server: SavedServer | null;
  readonly onCancel: () => void;
  readonly onConfirm: (server: SavedServer) => void;
}) {
  const forget = server?.id === PAGE_SERVER_ID;
  return (
    <Dialog
      open={server !== null}
      onClose={onCancel}
      title={forget ? "Forget the token?" : "Remove this server?"}
      footer={
        <>
          <Button data-autofocus="" onClick={onCancel}>
            Cancel
          </Button>
          <Button variant="danger" onClick={() => server !== null && onConfirm(server)}>
            {forget ? "Forget token" : "Remove"}
          </Button>
        </>
      }
    >
      {server !== null ? (
        <p className="text-sm">
          {forget ? (
            <>
              This browser forgets the token for <strong>{server.name}</strong> (
              <span className="font-mono">{server.url}</span>). You will need to enter it again.
            </>
          ) : (
            <>
              This browser forgets <strong>{server.name}</strong> (
              <span className="font-mono">{server.url}</span>) and its token. The token keeps
              working on the server until it is revoked there.
            </>
          )}
        </p>
      ) : null}
    </Dialog>
  );
}

function AppearancePage() {
  const { theme, layout } = useApp();
  const state = useStore(theme);
  const side = useStore(layout).sidebar;
  const choices: [ThemePreference, string][] = [
    ["system", "Follow the system"],
    ["light", "Light"],
    ["dark", "Dark"],
  ];
  const sides: [SidebarSide, string][] = [
    ["right", "On the right"],
    ["left", "On the left"],
  ];
  return (
    <div className="flex flex-col gap-6">
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-2 text-sm font-medium">Theme</legend>
        {choices.map(([value, label]) => (
          <ControlRow key={value} id={`theme:${value}`} copy={label}>
            <label className="inline-flex items-center gap-2 text-sm">
              <input
                type="radio"
                name="theme"
                value={value}
                checked={state.preference === value}
                onChange={() => theme.set(value)}
              />
              {label}
            </label>
          </ControlRow>
        ))}
      </fieldset>
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-2 text-sm font-medium">Sidebar</legend>
        {sides.map(([value, label]) => (
          <ControlRow key={value} id={`sidebar:${value}`} copy={label}>
            <label className="inline-flex items-center gap-2 text-sm">
              <input
                type="radio"
                name="sidebar"
                value={value}
                checked={side === value}
                onChange={() => layout.setSidebar(value)}
              />
              {label}
            </label>
          </ControlRow>
        ))}
      </fieldset>
    </div>
  );
}

export const BUILTIN_SETTINGS: readonly SettingsPage[] = [
  { id: "servers", title: "Connection", order: 0, component: ServersPage },
  COMPUTERS_PAGE,
  { id: "appearance", title: "Appearance", order: 10, component: AppearancePage },
];
