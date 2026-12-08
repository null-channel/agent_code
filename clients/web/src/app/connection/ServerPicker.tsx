// The server switcher at the right of the title bar.

import { useState } from "react";
import { Menu } from "../../common/components/Menu";
import { useApp, useConnectionStatus, useStore } from "../../common/hooks/app";
import { Icon } from "../../common/icons/icons";
import { navigate } from "../router";
import { describeStatus } from "./ConnectionStatus";
import { ServerDialog } from "./ServerDialog";

export function ServerPicker() {
  const { servers } = useApp();
  const state = useStore(servers);
  const current = state.servers.find((s) => s.id === state.currentId) ?? null;
  const status = useConnectionStatus();
  const description = describeStatus(status, current?.name ?? null);
  const [adding, setAdding] = useState(false);
  return (
    <>
      <Menu
        align="end"
        triggerClassName="flex max-w-32 sm:max-w-48 min-w-0 items-center gap-2 rounded-md px-2 h-7 text-left text-sm font-semibold hover:bg-raised"
        label={
          <>
            <span className="sr-only">Choose a server: </span>
            <span
              className="ac-server-identity flex min-w-0 items-center gap-2"
              data-state={status.state}
              title={description}
            >
              <Icon name="server" className="shrink-0" />
              <span className="ac-server-name truncate">{current?.name ?? "No server"}</span>
              <span className="sr-only">{description}</span>
            </span>
            <Icon name="chevronDown" className="shrink-0 text-muted" />
          </>
        }
        items={[
          ...state.servers.map((s) => ({
            id: s.id,
            label: s.name,
            checked: s.id === state.currentId,
            onSelect: () => servers.setCurrent(s.id),
          })),
          "separator" as const,
          {
            id: "add",
            label: "Add server…",
            icon: "plus" as const,
            onSelect: () => setAdding(true),
          },
          {
            id: "manage",
            label: "Manage servers",
            icon: "settings" as const,
            onSelect: () => navigate("/settings/servers"),
          },
        ]}
      />
      <ServerDialog open={adding} onClose={() => setAdding(false)} />
    </>
  );
}
