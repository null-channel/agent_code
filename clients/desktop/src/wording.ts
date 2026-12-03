// What the web app says about where things are kept, as it is in the desktop app: the server
// list in the app's data directory, tokens in the system's credential store or, where none
// answers, a private file there (see src-tauri/src/store/secrets.rs). The browser's wording
// ("this browser's local storage") would be false here.

import type { HostWording } from "@agentcode/web";
import type { DesktopInfo } from "./context";

/** Where tokens are, as one phrase, from what the shell found at start. */
export function tokenPlace(info: DesktopInfo): string {
  const file = `a private file only you can read (${info.dataDir}/tokens.json)`;
  switch (info.secretStore) {
    case "keychain":
      return `your system's credential store (or, if it fails to answer, ${file})`;
    case "file":
      return `${file}: no credential store answered when the app started`;
    default:
      return `your system's credential store, or where none answers, ${file}`;
  }
}

/** The web app's `wording` option for the desktop app. */
export function desktopWording(info: DesktopInfo): HostWording {
  const tokens = tokenPlace(info);
  return {
    serverStorage: `Servers are kept in this app's data directory (${info.dataDir}/servers.json), and their tokens in ${tokens}.`,
    tokenStorage: `Tokens are kept in ${tokens}.`,
    thisClient: "this app",
  };
}
