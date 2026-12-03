// The server switcher at the top of the sidebar.

import { useState } from "react";
import { Menu } from "../../common/components/Menu";
import { useApp, useStore } from "../../common/hooks/app";
import { Icon } from "../../common/icons/icons";
import { navigate } from "../router";
import { ServerDialog } from "./ServerDialog";

export function ServerPicker() {
  const { servers } = useApp();
  const state = useStore(servers);
  const current = state.servers.find((s) => s.id === state.currentId) ?? null;
  const [adding, setAdding] = useState(false);
  return (
    <>
      <Menu
        ariaLabel="Choose a server"
        triggerClassName="flex w-full min-w-0 items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm font-semibold hover:bg-raised"
        label={
          <>
            <Icon name="server" />
            <span className="min-w-0 flex-1 truncate">{current?.name ?? "No server"}</span>
            <Icon name="chevronDown" />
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
