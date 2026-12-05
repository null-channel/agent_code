// @agentcode/desktop: the desktop shell's page. `main.tsx` is the window's entry; these
// exports are for tests and for another shell reusing the pieces (see README).

export { AttentionTracker, type AttentionUpdate, type Note } from "./attention";
export {
  type Booted,
  type BootOptions,
  boot,
  OPEN_SESSION_EVENT,
  openSession,
  probeLocal,
} from "./boot";
export { DESKTOP_KEYS } from "./commands";
export { type DesktopContext, type DesktopInfo, NOTIFICATIONS_KEY, Prefs } from "./context";
export {
  DESKTOP_FEATURE_ID,
  DesktopReactContext,
  desktopFeature,
  withDesktopFeature,
} from "./feature";
export { errorText, type Host, type HostChannel, inTauri, tauriHost } from "./host";
export {
  LinkConfirm,
  LinkOpener,
  type LinkOutcome,
  type LinkPrompt,
  type LinkReason,
} from "./links";
export {
  checkSshDestination,
  desktopAddresses,
  desktopConnectorFor,
  isShellUrl,
  LOCAL_NAME,
  LOCAL_URL,
  linkTargetFor,
  parseAddress,
  sshUrl,
} from "./servers";
export { DesktopStorage, SERVERS_KEY, type StorageLike, type StoredServers } from "./storage";
export { askState, TELEMETRY_ASKED_KEY, TelemetryQuestion, WHAT_WOULD_BE_SENT } from "./telemetry";
export { type LinkEvent, type LinkTarget, linkConnector, MAX_MESSAGE_BYTES } from "./transport";
export { desktopWording, tokenPlace } from "./wording";

/** Package name. */
export const packageName = "@agentcode/desktop";
