// The whole page against a fake shell: the app mounts with "This computer" reached through
// the bridge without a token, as a desktop client; status changes become notifications and
// the waiting count; a clicked notification opens its session; the web app's own server
// dialog takes ssh addresses without a token; the Desktop settings page turns notifications
// off; and a missing program gets its own screen. The first-launch question: telemetry.test.tsx.

import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { boot, OPEN_SESSION_EVENT } from "./boot";
import { NOTIFICATIONS_KEY } from "./context";
import { LOCAL_URL } from "./servers";
import { desktop, INFO, setBooted, start, stop, summary } from "./test/desktop";

afterEach(stop);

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
    expect(d.host.callsOf("set_attention").at(-1)).toEqual({ waiting: 1, running: false });

    d.event(summary("ses_1", "Fix the retry test", "running"));
    d.event(summary("ses_1", "Fix the retry test", "idle"));
    await waitFor(() => expect(d.host.callsOf("notify")).toHaveLength(2));
    expect(d.host.callsOf("notify")[1]?.note).toMatchObject({ title: "Finished a turn" });
    expect(d.host.callsOf("set_attention").slice(-2)).toEqual([
      { waiting: 0, running: true },
      { waiting: 0, running: false },
    ]);
  });

  it("animates the initial running session and clears the tray on disconnect", async () => {
    const d = desktop();
    await start(d);
    const latest = () => d.host.callsOf("set_attention").at(-1);
    await waitFor(() => expect(latest()).toEqual({ waiting: 0, running: true }));
    stop();
    expect(latest()).toEqual({ waiting: 0, running: false });
  });

  it("a clicked notification opens its session", async () => {
    const d = desktop();
    const b = await start(d);
    const serverId = b.services.servers.current()?.id as string;
    d.host.emit(OPEN_SESSION_EVENT, { serverId, sessionId: "ses_1" });
    expect(window.location.hash).toBe("#/s/ses_1");
  });

  it("the web app's server dialog adds an ssh server, asking for no token", async () => {
    const d = desktop();
    await start(d);
    window.location.hash = "#/settings/servers";
    fireEvent.click(await screen.findByRole("button", { name: /Add server/ }));
    const address = await screen.findByLabelText("Server address");
    expect(screen.getByText(/Also: ssh:\/\/user@host or local:\/\/this-computer/)).toBeTruthy();
    fireEvent.change(address, { target: { value: "ssh://me@lab" } });
    await screen.findByTestId("server-tokenless");
    expect(screen.queryByLabelText("Token")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Connect" }));
    await waitFor(() =>
      expect(d.saved.servers.servers.map((s) => s.url)).toContain("ssh://me@lab"),
    );
    expect(d.saved.servers.servers.find((s) => s.url === "ssh://me@lab")?.token).toBeUndefined();
    // Checked through the shell, then made current: the app connects to it through the shell.
    await waitFor(() => expect(d.links.at(-1)?.target).toEqual({ kind: "ssh", host: "me@lab" }));
    const init = d.received.filter((r) => r.method === "initialize").at(-1);
    expect(init?.params.token).toBeUndefined();
  });

  it("the web app's server dialog refuses an ssh destination that could be an option", async () => {
    const d = desktop();
    await start(d);
    window.location.hash = "#/settings/servers";
    fireEvent.click(await screen.findByRole("button", { name: /Add server/ }));
    fireEvent.change(await screen.findByLabelText("Server address"), {
      target: { value: "ssh://-oProxyCommand=sh" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect((await screen.findByRole("alert")).textContent).toContain("ssh://user@host");
    expect(d.links.some((l) => l.target.kind === "ssh")).toBe(false);
  });

  it("the Desktop settings page turns notifications off", async () => {
    const d = desktop();
    await start(d);
    window.location.hash = "#/settings/desktop";
    const box = await screen.findByRole("checkbox", { name: /Notify me/ });
    expect((box as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText(INFO.socket)).toBeTruthy();
    fireEvent.click(box);
    await waitFor(() => expect(d.saved.settings[NOTIFICATIONS_KEY]).toBe("off"));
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
    const booted = await booting;
    setBooted(booted);
    expect(booted.services.servers.current()?.url).toBe(LOCAL_URL);
  });

  it("goes straight to the app when the program is missing but a server runs", async () => {
    const d = desktop({ ...INFO, binary: null });
    const b = await start(d);
    expect(screen.queryByText("The agentcode program was not found")).toBeNull();
    expect(b.services.servers.current()?.url).toBe(LOCAL_URL);
  });
});
