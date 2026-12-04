// The whole page against a fake shell, for the page tests: `desktop()` makes a shell whose
// bridge leads to a small scripted server (initialize, lists, telemetry), `start` boots the
// page on it and `stop` unmounts it.

import type { SessionSummary } from "@agentcode/protocol";
import { type Booted, boot } from "../boot";
import type { DesktopInfo } from "../context";
import type { StoredServers } from "../storage";
import { FakeHost, type FakeLink, installBridge } from "./fake-host";

export const INFO: DesktopInfo = {
  version: "0.1.0",
  binary: { path: "/opt/agentcode/agentcode", source: "bundled" },
  searched: ["/opt/agentcode/agentcode"],
  socket: "/run/user/1000/agentcode/agentcode.sock",
  dataDir: "/home/me/.local/share/dev.agentcode.desktop",
  secretStore: "keychain",
  notificationClick: true,
};

const INIT = {
  protocol: 1,
  server: { id: "srv_0001", name: "this machine", version: "0.1.0" },
  scopes: ["read", "operate", "admin"],
  capabilities: { workspace: { checkpoints: false, worktrees: false } },
};

export function summary(id: string, title: string, status: string): SessionSummary {
  return {
    id,
    project_id: "prj_0001",
    agent_id: "helper",
    archived: false,
    status,
    title,
    created_at: "2026-01-01T00:00:00.000Z",
    updated_at: "2026-01-01T00:00:00.000Z",
    workspace: { mode: "in_place", path: "/home/me/p" },
  } as SessionSummary;
}

interface Received {
  link: number;
  method: string;
  params: Record<string, unknown>;
}

/** A shell whose bridge leads to a small scripted server. */
export function desktop(
  info: DesktopInfo = INFO,
  options: {
    telemetry?: Record<string, unknown>;
    settings?: Record<string, string>;
    /** Methods whose replies wait for `release()`. */
    hold?: readonly string[];
    /** What the shell says of an older local server left running (default: none). */
    outdated?: { busy: number } | null;
    /** Why `local_server_restart` fails, when it does. */
    restartFails?: string;
  } = {},
) {
  const host = new FakeHost();
  const saved: { servers: StoredServers; settings: Record<string, string> } = {
    servers: { servers: [], currentId: null },
    settings: { ...options.settings },
  };
  host.on("desktop_info", () => info);
  host.on("servers_load", () => saved.servers);
  host.on("settings_load", () => saved.settings);
  host.on("servers_save", (a) => {
    saved.servers = a.list as StoredServers;
  });
  host.on("settings_set", (a) => {
    saved.settings[a.key as string] = a.value as string;
  });
  let outdated = options.outdated ?? null;
  host.on("local_server_outdated", () => outdated);
  host.on("local_server_restart", () => {
    if (options.restartFails !== undefined) throw options.restartFails;
    outdated = null;
    return outdated;
  });
  host.on("notify", () => true);
  host.on("set_attention", () => {});
  const telemetry = {
    enabled: false,
    reason: "off by default",
    detail: { prompted: true, forced_off: false },
    ...options.telemetry,
  };
  const received: Received[] = [];
  /** Replies to methods in `options.hold`, sent by `release()`. */
  const held: (() => void)[] = [];
  const links: FakeLink[] = [];
  const sessions = [summary("ses_1", "Fix the retry test", "running")];
  installBridge(host, (link) => {
    links.push(link);
    link.server.onMessage((text) => {
      const msg = JSON.parse(text) as {
        id?: number;
        method: string;
        params?: Record<string, unknown>;
      };
      if (msg.id === undefined) return;
      received.push({ link: link.id, method: msg.method, params: msg.params ?? {} });
      const result =
        msg.method === "initialize"
          ? INIT
          : msg.method === "project/list"
            ? { projects: [] }
            : msg.method === "agent/list"
              ? { agents: [] }
              : msg.method === "session/list"
                ? { items: sessions }
                : msg.method === "telemetry/status"
                  ? telemetry
                  : msg.method === "telemetry/set"
                    ? { ...telemetry, enabled: msg.params?.enabled === true }
                    : msg.method === "telemetry/preview"
                      ? { report: { schema: 1, install_id: "8c1f", sessions: 3 } }
                      : {};
      const reply = () => link.server.send(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result }));
      if (options.hold?.includes(msg.method) === true) held.push(reply);
      else reply();
    });
  });
  const event = (session: SessionSummary) =>
    links[links.length - 1]?.server.send(
      JSON.stringify({
        jsonrpc: "2.0",
        method: "event",
        params: {
          scope: "server",
          ts: "2026-01-01T00:10:00.000Z",
          type: "session.changed",
          data: { session },
        },
      }),
    );
  /** Sends the replies held so far. */
  const release = () => {
    for (const reply of held.splice(0)) reply();
  };
  return { host, saved, received, links, event, release };
}

let booted: Booted | null = null;

/** Unmounts what `start` mounted. */
export function stop(): void {
  booted?.unmount();
  booted = null;
}

/** Records a page booted by hand, for `stop`. */
export function setBooted(b: Booted): void {
  booted = b;
}

export async function start(d: ReturnType<typeof desktop>): Promise<Booted> {
  const element = document.createElement("div");
  document.body.append(element);
  booted = await boot({
    host: d.host,
    element,
    strict: false,
    backoff: { initialMs: 5, maxMs: 20, jitter: false },
  });
  return booted;
}
