// The desktop storage under the web app's real ServerList: the list goes to the shell with
// its tokens (the shell splits them out), other keys go to settings, and writes keep their
// order.

import { ServerList } from "@agentcode/web";
import { describe, expect, it } from "vitest";
import { DesktopStorage, SERVERS_KEY, type StoredServers } from "./storage";
import { FakeHost, waitFor } from "./test/fake-host";

function shell(saved: StoredServers, settings: Record<string, string> = {}) {
  const host = new FakeHost();
  const state = { servers: saved, settings: { ...settings } };
  host.on("servers_load", () => state.servers);
  host.on("settings_load", () => state.settings);
  host.on("servers_save", (args) => {
    state.servers = args.list as StoredServers;
  });
  host.on("settings_set", (args) => {
    const key = args.key as string;
    if (args.value === null) delete state.settings[key];
    else state.settings[key] = args.value as string;
  });
  return { host, state };
}

describe("desktop storage", () => {
  it("is where the web app's server list reads and writes (the key it uses)", async () => {
    const { host, state } = shell({
      servers: [{ id: "s_1", name: "devbox", url: "wss://devbox/ws", token: "act_1" }],
      currentId: "s_1",
    });
    const storage = await DesktopStorage.load(host);
    const list = new ServerList(storage as unknown as Storage, null, [
      { name: "This computer", url: "local://this-computer" },
    ]);
    // The stored server and its token came from the shell.
    expect(list.current()).toEqual({
      id: "s_1",
      name: "devbox",
      url: "wss://devbox/ws",
      token: "act_1",
    });

    // Any change is written through, tokens included (the shell splits them out).
    list.add({ name: "lab", url: "ssh://lab" }, false);
    const local = list.getSnapshot().servers.find((s) => s.url === "local://this-computer");
    expect(local).toBeDefined();
    list.update("s_1", { token: "act_2" });
    await storage.flush();
    expect(host.callsOf("servers_save").length).toBeGreaterThan(0);
    expect(state.servers.servers.map((s) => s.url)).toEqual([
      "wss://devbox/ws",
      "local://this-computer",
      "ssh://lab",
    ]);
    expect(state.servers.servers[0]?.token).toBe("act_2");
    expect(state.servers.currentId).toBe("s_1");
    // Nothing went to the web view's own storage.
    expect(window.localStorage.length).toBe(0);
    expect(storage.getItem(SERVERS_KEY)).toContain("ssh://lab");

    list.remove("s_1");
    await storage.flush();
    expect(state.servers.servers.some((s) => s.id === "s_1")).toBe(false);
  });

  it("keeps other keys as settings and drops unchanged writes", async () => {
    const { host, state } = shell({ servers: [], currentId: null }, { theme: "dark" });
    const storage = await DesktopStorage.load(host);
    expect(storage.getItem("theme")).toBe("dark");
    expect(storage.getItem("missing")).toBeNull();
    storage.setItem("theme", "dark");
    storage.setItem("theme", "light");
    storage.setItem("other", "1");
    storage.removeItem("other");
    await storage.flush();
    expect(state.settings).toEqual({ theme: "light" });
    expect(host.callsOf("settings_set")).toEqual([
      { key: "theme", value: "light" },
      { key: "other", value: "1" },
      { key: "other", value: null },
    ]);
    expect(storage.key(0)).toBe(SERVERS_KEY);
    expect(storage.key(1)).toBe("theme");
    expect(storage.length).toBe(2);
  });

  it("ignores a server list it cannot read and reports failed writes", async () => {
    const { host, state } = shell({ servers: [], currentId: null });
    const errors: string[] = [];
    const storage = await DesktopStorage.load(host, (m) => errors.push(m));
    storage.setItem(SERVERS_KEY, "{ not json");
    await storage.flush();
    expect(host.callsOf("servers_save")).toHaveLength(0);

    host.on("servers_save", () => {
      throw "disk full";
    });
    storage.setItem(
      SERVERS_KEY,
      JSON.stringify({
        servers: [{ id: "a", name: "A", url: "ws://a/ws", token: "" }],
        currentId: "a",
      }),
    );
    await waitFor(() => errors.length === 1);
    expect(errors[0]).toContain("disk full");
    // The page keeps working with what it set; an empty token is no token.
    expect(JSON.parse(storage.getItem(SERVERS_KEY) as string)).toEqual({
      servers: [{ id: "a", name: "A", url: "ws://a/ws" }],
      currentId: "a",
    });
    expect(state.servers.servers).toEqual([]);
  });
});
