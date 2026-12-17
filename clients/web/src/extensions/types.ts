// The extension points of the web UI. Each feature package lives in its own directory
// under `src/features/<id>/` and exports from `src/features/<id>/index.ts(x)`:
//
//     export const feature: Feature = defineFeature({ id: "<id>", ... });
//
// The frame finds every feature directory by itself (see `registry.ts`), so adding a
// route, a settings page, a sidebar action or a session tab never means editing a shared
// file. The README of this package documents each point.

import type { AgentClient, ServerView, SessionView } from "@agentcode/client";
import type {
  Capabilities,
  InitializeResult,
  Scope,
  ServerCapabilities,
  Session,
  SessionId,
} from "@agentcode/protocol";
import type { ComponentType } from "react";
import type { IconName } from "../common/icons/icons";

/** The client's typed call function: `call("turn/start", { session_id, input })`. */
export type Call = AgentClient["call"];

/** What the frame knows about the connection, for features that need it. */
export interface ConnectionInfo {
  /** The connected client. */
  readonly client: AgentClient;
  /** The typed call function of `client`. */
  readonly call: Call;
  /** What `initialize` returned (server identity, scopes, server capabilities). */
  readonly server: InitializeResult;
  /** The scopes this connection holds: `read`, `operate`, `admin`. */
  readonly scopes: readonly Scope[];
}

/**
 * Props of every component mounted in a session: the timeline, the composer, the request
 * cards, session tabs and header actions. They mount only once the session's snapshot has
 * arrived, so `session` and `capabilities` are always present.
 */
export interface SessionFeatureProps {
  /** The session's live view from the session store (turns, items, requests, sync state). */
  readonly view: SessionView;
  /** `view.session`, never null here. */
  readonly session: Session;
  /** `view.capabilities`, never null here. Show and hide controls from these, never from names. */
  readonly capabilities: Capabilities;
  /** The client's typed call function. Session-scoped replies update `view` by themselves. */
  readonly call: Call;
  /** The client, for `loadOlder(sessionId)` and other non-call operations. */
  readonly client: AgentClient;
  /** The scopes this connection holds; without `operate`, hide controls that act. */
  readonly scopes: readonly Scope[];
  /** The server's own capabilities (`workspace.checkpoints`, `workspace.worktrees`). */
  readonly serverCapabilities: ServerCapabilities;
}

/** The fixed places in the session route that one feature fills. */
export interface SessionSlots {
  /** Turn changes beside the conversation. Owner: features/review. */
  readonly changes?: ComponentType<SessionFeatureProps>;
  /** The conversation: items by turn. Owner: `features/timeline`. */
  readonly timeline?: ComponentType<SessionFeatureProps>;
  /** Open requests (approval and question cards), above the composer. Owner: `features/composer`. */
  readonly requests?: ComponentType<SessionFeatureProps>;
  /** The prompt box and its pickers, at the bottom. Owner: `features/composer`. */
  readonly composer?: ComponentType<SessionFeatureProps>;
}

/** A tab next to "Conversation" in the session route, for example review or usage. */
export interface SessionTab {
  /** Unique across features; used in the URL: `#/s/<session>/<id>`. */
  readonly id: string;
  readonly label: string;
  /** Lower comes first. Default 100. */
  readonly order?: number;
  /** Shown only when this returns true (for example from capabilities). Default: always. */
  readonly visible?: (props: SessionFeatureProps) => boolean;
  readonly component: ComponentType<SessionFeatureProps>;
}

/** A button in the session header, next to the title. */
export interface SessionHeaderAction {
  readonly id: string;
  readonly order?: number;
  /** Renders the control itself (a button, a menu). Return null to hide it. */
  readonly component: ComponentType<SessionFeatureProps>;
}

/** Props of a feature route. */
export interface RouteProps {
  /** Params from the path pattern (`:name` segments, and `*` for a trailing wildcard). */
  readonly params: Readonly<Record<string, string>>;
  /** Null while not connected; render a quiet placeholder then. */
  readonly connection: ConnectionInfo | null;
  /** The server feed: projects, sessions and agents. */
  readonly serverView: ServerView;
}

/** A top-level page, for example `/usage`. */
export interface RouteContribution {
  /**
   * The path pattern, such as `/usage` or `/usage/:day`. Must not start with a built-in
   * prefix (`/s/`, `/settings`); those are ignored with a warning.
   */
  readonly path: string;
  /** Shown in the browser title while the route is open. */
  readonly title: string;
  /** Include this static route in the main menu with the given icon. */
  readonly menuIcon?: IconName;
  readonly component: ComponentType<RouteProps>;
}

/** Props of a settings page. */
export interface SettingsPageProps {
  /** Null while not connected; pages that need the server say so. */
  readonly connection: ConnectionInfo | null;
}

/** A page under Settings, reached at `#/settings/<id>`. */
export interface SettingsPage {
  readonly id: string;
  readonly title: string;
  /** Lower comes first. Built-in pages use 0 to 20. Default 100. */
  readonly order?: number;
  /**
   * Shown only when this returns true, for example only with the `admin` scope. Default:
   * always. A page left out is not listed, and its address says it is not available.
   */
  readonly visible?: (props: SettingsPageProps) => boolean;
  readonly component: ComponentType<SettingsPageProps>;
}

/** Props of a sidebar action's dialog. */
export interface SidebarDialogProps {
  readonly close: () => void;
  readonly connection: ConnectionInfo | null;
  readonly serverView: ServerView;
}

/** An entry in the sidebar's action list: a link to a route, or a button opening a dialog. */
export interface SidebarAction {
  readonly id: string;
  readonly label: string;
  /** An icon name from `common/icons`. */
  readonly icon?: IconName;
  readonly order?: number;
  /** An in-app path to open, such as `/usage`. */
  readonly to?: string;
  /** Or a dialog to open. */
  readonly dialog?: ComponentType<SidebarDialogProps>;
  /** Optional compact view below the action's bar. Mounted only while expanded. */
  readonly panel?: ComponentType<Pick<SidebarDialogProps, "connection" | "serverView">>;
}

/** Props of a component mounted once in the frame, on every route. */
export interface GlobalProps {
  readonly connection: ConnectionInfo | null;
  readonly serverView: ServerView;
  /** The session open in the main area, if any. */
  readonly openSessionId: SessionId | null;
}

/** Everything one feature contributes. Every member is optional. */
export interface Feature {
  /** Must equal the feature's directory name under `src/features/`. */
  readonly id: string;
  readonly session?: SessionSlots & {
    readonly tabs?: readonly SessionTab[];
    readonly headerActions?: readonly SessionHeaderAction[];
  };
  readonly routes?: readonly RouteContribution[];
  readonly settings?: readonly SettingsPage[];
  readonly sidebar?: readonly SidebarAction[];
  /**
   * Components mounted once in the frame on every route (for example a popover listing
   * every session that is waiting for an answer). They render nothing they do not need.
   */
  readonly global?: readonly ComponentType<GlobalProps>[];
}

/** Identity helper that type-checks a feature definition. */
export function defineFeature(feature: Feature): Feature {
  return feature;
}
