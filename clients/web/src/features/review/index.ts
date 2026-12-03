// Feature: review, usage and settings. Owned by work package A8. This directory holds
// PLACEHOLDERS that A8 replaces. They show each remaining extension point once: a session
// tab, a route, a sidebar action and a settings page.

import { defineFeature } from "../../extensions/types";
import { AgentsSettings } from "./AgentsSettings";
import { ChangesTab } from "./ChangesTab";
import { UsagePage } from "./UsagePage";

export const feature = defineFeature({
  id: "review",
  session: {
    tabs: [
      {
        id: "changes",
        label: "Changes",
        order: 10,
        visible: (p) => p.serverCapabilities.workspace.checkpoints,
        component: ChangesTab,
      },
    ],
  },
  routes: [{ path: "/usage", title: "Usage", component: UsagePage }],
  sidebar: [{ id: "usage", label: "Usage", icon: "chart", to: "/usage", order: 10 }],
  settings: [{ id: "agents", title: "Agents", order: 30, component: AgentsSettings }],
});
