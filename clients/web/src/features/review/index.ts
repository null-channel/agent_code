// Feature: review, usage and settings (work package A8).
//
// - Session tabs: Changes (diffs and revert), Workflows (manual actions) and Usage (the
//   six numbers for the session and by turn).
// - Route /usage: totals by day, agent, model and project over a period, drill-down to the
//   turns, export as CSV and JSON.
// - Settings pages: Agents, Access (tokens and pairing; admin only), Telemetry, About.
// - The Vim keys of these screens (`keys.ts`), and the commands `:diff` and `:revert` (on
//   every tab of a session, from a header action that draws nothing), `:usage` and
//   `:telemetry` (app-wide).
// - The Push button on a session's changes (`push/`), with "Push after every turn" and "Open
//   pull request" behind its menu, the dialog they open (what will be committed and pushed,
//   and the message), and the commands `:push` and `:pr`.

import { hasScope } from "../../common";
import { QUESTIONS } from "../../common/questions";
import { SecretsPage } from "../../common/secrets/Secrets";
import { defineFeature } from "../../extensions/types";
import { ChangesTab } from "./changes/ChangesTab";
import { ConversationChanges } from "./changes/ConversationChanges";
import { SessionCommands } from "./changes/SessionCommands";
import { ReviewCommands } from "./commands";
import { ModelServersPage } from "./local-models/ModelServersPage";
import { AboutPage } from "./settings/AboutPage";
import { AccessPage } from "./settings/AccessPage";
import { AgentsPage } from "./settings/AgentsPage";
import { TelemetryPage } from "./settings/TelemetryPage";
import { SessionUsageTab } from "./usage/SessionUsageTab";
import { UsagePage } from "./usage/UsagePage";
import { UsageSidebar } from "./usage/UsageSidebar";
import { supportsWorkflows } from "./workflows/model";
import { SessionWorkflows } from "./workflows/SessionWorkflows";
import { WorkflowsPage } from "./workflows/WorkflowsPage";

export const feature = defineFeature({
  id: "review",
  session: {
    changes: ConversationChanges,
    tabs: [
      {
        id: "changes",
        visible: ({ session }) => session.project_id !== QUESTIONS,
        label: "Changes",
        order: 10,
        component: ChangesTab,
      },
      {
        id: "workflows",
        label: "Workflows",
        order: 15,
        visible: ({ session, scopes, serverCapabilities }) =>
          session.project_id !== QUESTIONS &&
          supportsWorkflows(serverCapabilities) &&
          hasScope(scopes, "admin") &&
          hasScope(scopes, "operate"),
        component: SessionWorkflows,
      },
      { id: "usage", label: "Usage", order: 20, component: SessionUsageTab },
    ],
    headerActions: [{ id: "review-commands", component: SessionCommands }],
  },
  global: [ReviewCommands],
  routes: [{ path: "/usage", title: "Usage", component: UsagePage }],
  sidebar: [
    { id: "usage", label: "Usage", icon: "chart", to: "/usage", panel: UsageSidebar, order: 10 },
  ],
  settings: [
    {
      id: "workflows",
      title: "Workflows",
      order: 35,
      component: WorkflowsPage,
      visible: ({ connection }) =>
        connection !== null &&
        hasScope(connection.scopes, "admin") &&
        supportsWorkflows(connection.server.capabilities),
    },
    { id: "agents", title: "Agents", order: 30, component: AgentsPage },
    {
      id: "model-servers",
      title: "Model Servers",
      order: 32,
      visible: ({ connection }) => connection !== null && hasScope(connection.scopes, "admin"),
      component: ModelServersPage,
    },
    {
      id: "secrets",
      title: "Secrets",
      order: 39,
      component: SecretsPage,
      visible: ({ connection }) => connection !== null && hasScope(connection.scopes, "admin"),
    },
    {
      id: "access",
      title: "Access",
      order: 40,
      // Tokens and pairing need the admin scope; without it the page is left out.
      visible: ({ connection }) => connection !== null && hasScope(connection.scopes, "admin"),
      component: AccessPage,
    },
    { id: "telemetry", title: "Telemetry", order: 50, component: TelemetryPage },
    { id: "about", title: "About", order: 90, component: AboutPage },
  ],
});
