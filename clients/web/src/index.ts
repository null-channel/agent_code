// @agentcode/web: the web UI. The served build's entry is `main.tsx`; this module is for
// code that embeds the app (the desktop shell) and for the feature packages' types.

export { App, type AppOptions, createServices, disposeServices } from "./app/App";
export type { ConnectorFor } from "./app/connection/connection";
export {
  type HostAddresses,
  normaliseServerUrl,
  PAGE_SERVER_ID,
  pageServer,
  type SavedServer,
  ServerList,
} from "./app/connection/servers";
export type { AppServices } from "./app/context";
export { mount } from "./app/mount";
export type { ThemePreference } from "./app/theme";
// For the host's own dialogs, so they behave as the app's do from the keyboard.
export { ControlRow, type ControlRowProps } from "./common/components/ControlRow";
export { ScrollArea, type ScrollAreaProps } from "./common/components/ScrollArea";
export { type FocusTrapOptions, useFocusTrap } from "./common/hooks/focus-trap";
// The Vim keys, for the host's own screens (see the README, "Keyboard: the Vim keys").
export * from "./common/hooks/keys";
export {
  DEFAULT_WORDING,
  type ExternalLink,
  type HostIntegration,
  type HostWording,
} from "./common/host";
export { buildRegistry, type Registry } from "./extensions/registry";
export * from "./extensions/types";

/** Package name. */
export const packageName = "@agentcode/web";
