// The whole page against a fake shell: the app mounts with "This computer" reached through
// the bridge without a token, as a desktop client; status changes become notifications and
// the waiting count; a clicked notification opens its session; the Desktop settings page
// adds ssh servers and turns notifications off; and a missing program gets its own screen.

import type { SessionSummary } from "@agentcode/protocol";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { type Booted, boot, OPEN_SESSION_EVENT } from "./boot";
import type { DesktopInfo } from "./context";
import { NOTIFICATIONS_KEY } from "./context";
import { LOCAL_URL } from "./servers";
import type { StoredServers } from "./storage";
import { FakeHost, type FakeLink, installBridge } from "./test/fake-host";

const INFO: DesktopInfo = {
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

function summary(id: string, title: string, status: string): SessionSummary {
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
function desktop(info: DesktopInfo = INFO) {
  const host = new FakeHost();
  const saved: { servers: StoredServers; settings: Record<string, string> } = {
    servers: { servers: [], currentId: null },
    settings: {},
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
  host.on("notify", () => true);
  host.on("set_attention", () => {});
  const received: Received[] = [];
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
                : {};
      link.server.send(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result }));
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
  return { host, saved, received, links, event };
}

let booted: Booted | null = null;

afterEach(() => {
  booted?.unmount();
  booted = null;
});

async function start(d: ReturnType<typeof desktop>): Promise<Booted> {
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

describe("the desktop page", () => {
  it("connects to this computer through the shell, as a desktop client, without a token", async () => {
    const d = desktop();
    const b = await start(d);
    const current = b.services.servers.current();
    expect(current?.name).toBe("This computer");
    expect(current?.url).toBe(LOCAL_URL);
    await waitFor(() => expect(d.received.some((r) => r.method === "session/list")).toBe(true));
    expect(d.links[0]?.target).toEqual({ kind: "local" });
    const init = d.received.find((r) => r.method === "initialize");
    expect(init?.params.client).toEqual({
      name: "agentcode.desktop",
      version: "0.1.0",
      kind: "desktop",
    });
    expect(init?.params.token).toBeUndefined();
    // The list was saved to the shell, not to the web view's storage.
    await waitFor(() => expect(d.saved.servers.servers.map((s) => s.url)).toEqual([LOCAL_URL]));
    expect(window.localStorage.length).toBe(0);
  });

  it("notifies when a session needs an answer or finishes, and counts the waiting ones", async () => {
    const d = desktop();
    await start(d);
    await waitFor(() =>
      expect(screen.getAllByText("Fix the retry test").length).toBeGreaterThan(0),
    );
    d.event(summary("ses_1", "Fix the retry test", "waiting"));
    await waitFor(() => expect(d.host.callsOf("notify")).toHaveLength(1));
    expect(d.host.callsOf("notify")[0]?.note).toEqual({
      title: "Waiting for your answer",
      body: "Fix the retry test",
      serverId: expect.any(String),
      sessionId: "ses_1",
    });
    await waitFor(() => expect(d.host.callsOf("set_attention").at(-1)).toEqual({ waiting: 1 }));

    d.event(summary("ses_1", "Fix the retry test", "running"));
    d.event(summary("ses_1", "Fix the retry test", "idle"));
    await waitFor(() => expect(d.host.callsOf("notify")).toHaveLength(2));
    expect(d.host.callsOf("notify")[1]?.note).toMatchObject({ title: "Finished a turn" });
    await waitFor(() => expect(d.host.callsOf("set_attention").at(-1)).toEqual({ waiting: 0 }));
  });

  it("a clicked notification opens its session", async () => {
    const d = desktop();
    const b = await start(d);
    const serverId = b.services.servers.current()?.id as string;
    d.host.emit(OPEN_SESSION_EVENT, { serverId, sessionId: "ses_1" });
    expect(window.location.hash).toBe("#/s/ses_1");
  });

  it("the Desktop settings page adds ssh servers and turns notifications off", async () => {
    const d = desktop();
    await start(d);
    window.location.hash = "#/settings/desktop";
    const host = await screen.findByPlaceholderText("user@devbox");
    fireEvent.change(host, { target: { value: "bad host" } });
    fireEvent.click(screen.getByRole("button", { name: "Add ssh server" }));
    expect(screen.getByRole("alert").textContent).toContain("without spaces");
    fireEvent.change(host, { target: { value: "me@lab" } });
    fireEvent.click(screen.getByRole("button", { name: "Add ssh server" }));
    await waitFor(() =>
      expect(d.saved.servers.servers.map((s) => s.url)).toContain("ssh://me@lab"),
    );
    // Adding makes it current: the app connects to it through the shell.
    await waitFor(() => expect(d.links.at(-1)?.target).toEqual({ kind: "ssh", host: "me@lab" }));

    const box = screen.getByRole("checkbox", { name: /Notify me/ });
    expect((box as HTMLInputElement).checked).toBe(true);
    fireEvent.click(box);
    await waitFor(() => expect(d.saved.settings[NOTIFICATIONS_KEY]).toBe("off"));
    await waitFor(() =>
      expect(
        d.received.some((r) => r.method === "session/list" && r.link === d.links.at(-1)?.id),
      ).toBe(true),
    );
    d.event(summary("ses_1", "Fix the retry test", "waiting"));
    await new Promise((r) => setTimeout(r, 50));
    expect(d.host.callsOf("notify")).toHaveLength(0);
  });

  it("says what is missing when there is no program and no running server", async () => {
    const d = desktop({
      ...INFO,
      binary: null,
      searched: ["/opt/app/agentcode", "/usr/bin/agentcode"],
    });
    d.host.on("link_open", () => {
      throw "no server is running and the agentcode program was not found";
    });
    const element = document.createElement("div");
    document.body.append(element);
    const booting = boot({ host: d.host, element, strict: false });
    await screen.findByText("The agentcode program was not found");
    expect(screen.getByText("/usr/bin/agentcode")).toBeTruthy();
    expect(screen.getByText(/no server is running/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Continue/ }));
    booted = await booting;
    expect(booted.services.servers.current()?.url).toBe(LOCAL_URL);
  });

  it("goes straight to the app when the program is missing but a server runs", async () => {
    const d = desktop({ ...INFO, binary: null });
    const b = await start(d);
    expect(screen.queryByText("The agentcode program was not found")).toBeNull();
    expect(b.services.servers.current()?.url).toBe(LOCAL_URL);
  });
});
