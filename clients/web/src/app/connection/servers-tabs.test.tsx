// The server list across tabs (each change is made to what storage holds, and another tab's
// changes are picked up), and an embedding application's own addresses (accepted in the
// server dialog, no token asked for or offered).

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { FakeServer } from "../../test/fake-server";
import { renderApp } from "../../test/render";
import { ServerList } from "./servers";

const KEY = "agentcode.web.servers.v1";

function otherTabWrote(storage: Storage) {
  window.dispatchEvent(new StorageEvent("storage", { key: KEY, storageArea: storage }));
}

describe("the server list in two tabs", () => {
  it("never overwrites what another tab added, removed or changed", () => {
    const storage = window.localStorage;
    const a = new ServerList(storage, null);
    const b = new ServerList(storage, null);
    const x = a.add({ name: "x", url: "ws://x/ws" });
    // B has not seen X; its own change keeps it.
    const y = b.add({ name: "y", url: "ws://y/ws" });
    const stored = () =>
      (JSON.parse(storage.getItem(KEY) ?? "{}") as { servers: { name: string }[] }).servers.map(
        (s) => s.name,
      );
    expect(stored()).toEqual(["x", "y"]);
    // A gives X a token while B removes Y: both stand.
    a.update(x.id, { token: "act_x" });
    b.remove(y.id);
    expect(stored()).toEqual(["x"]);
    const kept = JSON.parse(storage.getItem(KEY) ?? "{}") as { servers: { token?: string }[] };
    expect(kept.servers[0]?.token).toBe("act_x");
    a.dispose();
    b.dispose();
  });

  it("keeps the initial servers through later changes", () => {
    const list = new ServerList(window.localStorage, null, [
      { name: "This computer", url: "local://this-computer" },
    ]);
    list.add({ name: "lab", url: "ssh://lab" }, false);
    expect(list.getSnapshot().servers.map((s) => s.url)).toEqual([
      "local://this-computer",
      "ssh://lab",
    ]);
    list.dispose();
  });

  it("shows another tab's changes, keeping this tab's current server", () => {
    const storage = window.localStorage;
    const a = new ServerList(storage, null);
    const x = a.add({ name: "x", url: "ws://x/ws" });
    const b = new ServerList(storage, null);
    expect(b.current()?.id).toBe(x.id);
    const z = a.add({ name: "z", url: "ws://z/ws" });
    otherTabWrote(storage);
    expect(b.getSnapshot().servers.map((s) => s.name)).toEqual(["x", "z"]);
    // A chose Z, B stays on X.
    expect(a.current()?.id).toBe(z.id);
    expect(b.current()?.id).toBe(x.id);
    // An event for another key or another storage is not this list's.
    a.remove(z.id);
    window.dispatchEvent(new StorageEvent("storage", { key: "other", storageArea: storage }));
    expect(b.getSnapshot().servers).toHaveLength(2);
    b.dispose();
    otherTabWrote(storage);
    // Disposed: no longer listening.
    expect(b.getSnapshot().servers).toHaveLength(2);
    a.dispose();
  });
});

describe("an embedding application's own addresses", () => {
  const addresses = {
    parse: (input: string) => (input.trim().startsWith("ssh://") ? input.trim() : null),
    needsNoToken: (url: string) => url.startsWith("ssh://") || url.startsWith("local://"),
    hint: "ssh://host",
  };

  it("are accepted in the server dialog without asking for a token", async () => {
    const server = new FakeServer();
    renderApp({ connectorFor: server.connectorFor, saved: [], addresses });
    const user = userEvent.setup();
    const banner = await screen.findByText("Add a server to start.");
    await user.click(
      within(banner.parentElement as HTMLElement).getByRole("button", { name: "Add server" }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Also: ssh:\/\/host/)).toBeTruthy();
    await user.type(within(dialog).getByLabelText("Server address"), "ssh://devbox");
    expect(within(dialog).getByTestId("server-tokenless")).toBeTruthy();
    expect(within(dialog).queryByLabelText("Token")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));
    // The check, then the connection: neither carries a token.
    await waitFor(() => expect(server.requests("initialize")).toHaveLength(2));
    for (const r of server.requests("initialize")) {
      expect((r.params as Record<string, unknown>).token).toBeUndefined();
    }
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("offer no token controls for a server that needs none", async () => {
    const server = new FakeServer();
    window.location.hash = "#/settings/servers";
    renderApp({
      connectorFor: server.connectorFor,
      saved: [{ id: "s_local", name: "This computer", url: "local://this-computer" }],
      addresses,
    });
    const item = (await screen.findByText("local://this-computer")).closest("li") as HTMLElement;
    expect(within(item).getByText("No token needed")).toBeTruthy();
    expect(within(item).queryByRole("button", { name: /token|Sign in/ })).toBeNull();
  });
});
