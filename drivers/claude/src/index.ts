// @agentcode/driver-claude: the Claude driver, a stdio driver built on the Claude Agent SDK.
// `src/main.ts` is the process entry point; this module exports the pieces for tests and reuse.

export { BRIDGE_VERSION, type ClaudeDriverOptions, createClaudeDriver } from "./driver.js";
export {
  findOnPath,
  INSTALL_URL,
  type Installation,
  parseVersion,
  systemInstallation,
} from "./install.js";
export { notInstalledMessage, SIGN_IN_MESSAGE } from "./probe.js";
export { type ClaudeQuery, type ClaudeSdk, loadClaudeSdk } from "./sdk.js";
export { type ClaudeSettings, parseSettings } from "./settings.js";
export { decodeToken, encodeToken } from "./token.js";
