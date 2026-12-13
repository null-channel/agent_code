import type { SessionStatus } from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { renderApp, savedServer } from "../../test/render";
import { disposeServices } from "../App";
import { project, summary, World } from "./test-world";

function world(status: SessionStatus = "idle") {
  return new World([project("prj", "Project")], [summary("ses", "prj", "Work", { status })]);
}

function change(w: World, status: SessionStatus, title = "Work") {
  const session = summary("ses", "prj", title, { status });
  w.sessions = [session];
  w.emit("session.changed", { session });
}

async function dot(label: string, color: string) {
  const sidebar = within(screen.getByTestId("sidebar"));
  const el = await sidebar.findByTitle(label);
  expect(el.classList.contains(color)).toBe(true);
  return sidebar.getByRole("link", { name: new RegExp(label) });
}

describe("session dots", () => {
  it("distinguishes active work, requests, unread results and reviewed sessions", async () => {
    const user = userEvent.setup();
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const w = world().render();
    await dot("Idle", "bg-muted");
    change(w, "running");
    await dot("Running", "bg-ok");
    change(w, "waiting");
    await dot("Waiting for you", "bg-warn");
    change(w, "idle");
    const link = await dot("Finished, unread", "bg-accent");

    // Selecting a row before its conversation has loaded doesn't count.
    w.holding.add("session/subscribe");
    await user.click(link);
    await waitFor(() => expect(w.calls("session/subscribe")).toHaveLength(1));
    await dot("Finished, unread", "bg-accent");
    w.release();
    await screen.findByTestId("session-view");
    await dot("Idle", "bg-muted");
    change(w, "idle", "Renamed");
    await within(screen.getByTestId("sidebar")).findByText("Renamed");
    await dot("Idle", "bg-muted");
  });

  it("only reviews an open conversation in the foreground, including later turns", async () => {
    const focused = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    window.location.hash = "#/s/ses";
    const w = world("running").render();
    await screen.findByTestId("session-view");
    await dot("Running", "bg-ok");
    w.emitSession("ses", "session.updated", { status: "idle" });
    change(w, "idle");
    await dot("Finished, unread", "bg-accent");
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
    focused.mockReturnValue(true);
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    await dot("Finished, unread", "bg-accent");
    hidden.mockReturnValue(false);
    act(() => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await dot("Idle", "bg-muted");

    change(w, "running");
    w.emitSession("ses", "session.updated", { status: "running" });
    await dot("Running", "bg-ok");
    w.emitSession("ses", "session.updated", { status: "idle" });
    change(w, "idle");
    await dot("Idle", "bg-muted");
  });

  it("tracks quick turns without storage and forgets them when the server address changes", async () => {
    const a = world();
    const b = world();
    const local = savedServer();
    const { services } = renderApp({
      storage: null,
      initialServers: [local],
      connectorFor: (url) => (url === local.url ? a : b).server.connector,
    });
    await dot("Idle", "bg-muted");
    change(a, "running");
    change(a, "idle");
    await dot("Finished, unread", "bg-accent");
    const id = services.servers.current()?.id;
    if (!id) throw new Error("No current server");
    act(() => services.servers.update(id, { url: "ssh://other" }));
    await dot("Idle", "bg-muted");
    change(b, "running");
    change(b, "error");
    await dot("Error", "bg-danger");
  });

  it("remembers work across restarts and keeps matching IDs on different servers separate", async () => {
    const local = savedServer();
    const remote = { id: "remote", name: "Remote", url: "ssh://remote" };
    const a = world("running");
    const b = world();
    const options = {
      saved: [local, remote],
      connectorFor: (url: string) => (url === local.url ? a : b).server.connector,
    };
    const first = renderApp(options);
    await dot("Running", "bg-ok");
    first.unmount();
    disposeServices(first.services);

    a.sessions = world().sessions;
    const next = renderApp(options);
    await dot("Finished, unread", "bg-accent");
    act(() => next.services.servers.setCurrent(remote.id));
    await dot("Idle", "bg-muted");
    act(() => next.services.servers.setCurrent(local.id));
    await dot("Finished, unread", "bg-accent");
  });
});
