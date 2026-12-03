// Server addresses in the desktop app. The web app keeps one URL per saved server; besides
// `ws://` and `wss://`, the desktop app uses two of its own:
//
//   local://this-computer   the local server's Unix socket; no token
//   ssh://<destination>     `ssh <destination> agentcode connect --stdio`; no token
//
// `connectorFor` maps each to a link through the shell, WebSocket servers included: the page
// itself may open no network connection, and the shell reaches a WebSocket server that is
// not in the saved list only for the server dialog's check.

import type { Connector } from "@agentcode/client";
import type { HostAddresses } from "@agentcode/web";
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

/** What the shell connects to for a saved server's URL. */
export function linkTargetFor(url: string): LinkTarget {
  if (url === LOCAL_URL) return { kind: "local" };
  if (url.startsWith(SSH_PREFIX)) {
    const host = checkSshDestination(url.slice(SSH_PREFIX.length));
    // An unusable destination still goes to the shell, which refuses it with a reason the
    // connection banner shows.
    return { kind: "ssh", host: host ?? url.slice(SSH_PREFIX.length) };
  }
  // A WebSocket server; anything else the shell refuses with a reason the banner shows.
  return { kind: "web_socket", url };
}

/** Whether a URL is one of the desktop's own (local or ssh), which need no token. */
export function isShellUrl(url: string): boolean {
  return linkTargetFor(url).kind !== "web_socket";
}

/**
 * What a person may type as a server address besides WebSocket ones: `ssh://<destination>`
 * (also `ssh <destination>`) and the local server's address. Null when the text is neither,
 * so the web app reads it as a WebSocket address (and refuses it if it is not one either).
 */
export function parseAddress(input: string): string | null {
  const text = input.trim();
  if (text === LOCAL_URL) return LOCAL_URL;
  if (text.startsWith(SSH_PREFIX)) return sshUrl(text.slice(SSH_PREFIX.length));
  if (/^ssh\s/.test(text)) return sshUrl(text.slice(4));
  return null;
}

/** The desktop's own addresses, for the web app's server dialog and Servers page. */
export const desktopAddresses: HostAddresses = {
  parse: parseAddress,
  needsNoToken: isShellUrl,
  hint: `ssh://user@host or ${LOCAL_URL}`,
};

/**
 * The web app's `connectorFor`: every server through the shell. Before a WebSocket link,
 * `saved` resolves once the server list the page holds has reached the shell, which gives a
 * full link only to a server in its saved list: a server just added is connected to at once.
 */
export function desktopConnectorFor(
  host: Host,
  saved: () => Promise<void> = () => Promise.resolve(),
): (url: string) => Connector {
  return (url) => {
    const target = linkTargetFor(url);
    const connect = linkConnector(host, target);
    return target.kind === "web_socket" ? () => saved().then(connect) : connect;
  };
}
