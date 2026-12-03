// Server addresses in the desktop app. The web app keeps one URL per saved server; besides
// `ws://` and `wss://` (reached by the page itself, as in a browser), the desktop app uses
// two of its own:
//
//   local://this-computer   the local server's Unix socket, through the shell; no token
//   ssh://<destination>     `ssh <destination> agentcode connect --stdio`, through the shell
//
// `connectorFor` maps each to a transport.

import { type Connector, webSocketConnector } from "@agentcode/client";
import type { Host } from "./host";
import { type LinkTarget, linkConnector } from "./transport";

/** The local server's address in the server list. */
export const LOCAL_URL = "local://this-computer";
/** Its name in the server list. */
export const LOCAL_NAME = "This computer";

const SSH_PREFIX = "ssh://";

/**
 * Checks an ssh destination as the shell does (`check_ssh_host` in src-tauri/src/target.rs):
 * a host, `user@host` or an alias from `~/.ssh/config`; no spaces or control characters;
 * not starting with `-`. Returns the trimmed destination, or null.
 */
export function checkSshDestination(input: string): string | null {
  const host = input.trim();
  if (host === "" || host.length > 255 || host.startsWith("-")) return null;
  // biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are what is refused
  if (/[\s\u0000-\u001f\u007f]/.test(host)) return null;
  if (host.includes("/")) return null;
  return host;
}

/** The server-list address of an ssh destination, or null when it is not usable. */
export function sshUrl(destination: string): string | null {
  const host = checkSshDestination(destination);
  return host === null ? null : `${SSH_PREFIX}${host}`;
}

/** What the shell connects to for a saved server's URL; null for WebSocket URLs. */
export function linkTargetFor(url: string): LinkTarget | null {
  if (url === LOCAL_URL) return { kind: "local" };
  if (url.startsWith(SSH_PREFIX)) {
    const host = checkSshDestination(url.slice(SSH_PREFIX.length));
    // An unusable destination still goes to the shell, which refuses it with a reason the
    // connection banner shows.
    return { kind: "ssh", host: host ?? url.slice(SSH_PREFIX.length) };
  }
  return null;
}

/** Whether a URL is reached through the shell (and so needs no token). */
export function isShellUrl(url: string): boolean {
  return linkTargetFor(url) !== null;
}

/** The web app's `connectorFor`: the shell for local and ssh, WebSocket otherwise. */
export function desktopConnectorFor(
  host: Host,
  webSocket: (url: string) => Connector = (url) => webSocketConnector(url),
): (url: string) => Connector {
  return (url) => {
    const target = linkTargetFor(url);
    return target === null ? webSocket(url) : linkConnector(host, target);
  };
}
