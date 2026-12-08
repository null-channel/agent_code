import { ERROR_CODES } from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderApp, savedServer } from "../../test/render";
import { disposeServices } from "../App";
import { navigate } from "../router";
import { project, summary, World } from "../sidebar/test-world";

const local = savedServer();
const remote = { id: "remote", name: "Remote", url: "ssh://remote" };
const saved = [local, remote];

/**
 * Lets the session just shown settle: an empty session puts the caret in its prompt a
 * moment after its heading shows, which would take the keys pressed next.
 */
async function settle() {
  await act(() => new Promise((r) => setTimeout(r, 50)));
}

function machine(id: string, title: string) {
  return new World([project("prj", "Project")], [summary(id, "prj", title)]);
}

describe("the session on each computer", () => {
  it("cycles by keyboard in picker order and returns to each computer's session", async () => {
    const a = machine("ses_a", "Local work");
    const b = machine("ses_b", "Remote work");
    window.location.hash = "#/s/ses_a";
    renderApp({
      saved,
      connectorFor: (url) => (url === local.url ? a : b).server.connector,
    });
    const user = userEvent.setup();
    await screen.findByRole("heading", { name: "Local work" });
    await settle();
    screen.getByRole("main").focus();
    await user.keyboard("]m");
    const sidebar = within(screen.getByTestId("sidebar"));
    await user.click(await sidebar.findByRole("link", { name: /Remote work/ }));
    await screen.findByRole("heading", { name: "Remote work" });
    expect(b.calls("session/subscribe").map((r) => r.session_id)).toEqual(["ses_b"]);

    // Leaving through Settings retains the last conversation. Forward wraps to local.
    act(() => navigate("/settings/servers"));
    await screen.findByRole("button", { name: "Use" });
    screen.getByRole("main").focus();
    await user.keyboard("]m");
    await screen.findByRole("heading", { name: "Local work" });
    await settle();
    screen.getByRole("main").focus();
    await user.keyboard("[[m");
    await screen.findByRole("heading", { name: "Remote work" });
    expect(a.calls("session/subscribe").map((r) => r.session_id)).toEqual(["ses_a", "ses_a"]);
  });

  it("opens a pending session link when the first computer is added", async () => {
    const a = machine("ses_a", "Linked session");
    window.location.hash = "#/s/ses_a";
    const { services } = renderApp({ connectorFor: a.server.connectorFor });
    act(() => services.servers.add(local));
    await screen.findByRole("heading", { name: "Linked session" });
  });

  it("keeps sessions with matching IDs separate when storage is unavailable", async () => {
    const a = machine("ses_same", "Local work");
    const b = machine("ses_same", "Remote work");
    window.location.hash = "#/s/ses_same";
    renderApp({
      storage: null,
      initialServers: saved,
      connectorFor: (url) => (url === local.url ? a : b).server.connector,
    });
    const user = userEvent.setup();
    await screen.findByRole("heading", { name: "Local work" });
    await settle();
    screen.getByRole("main").focus();
    await user.keyboard("]m");
    const sidebar = within(screen.getByTestId("sidebar"));
    await user.click(await sidebar.findByRole("link", { name: /Remote work/ }));
    await screen.findByRole("heading", { name: "Remote work" });
    await settle();
    screen.getByRole("main").focus();
    await user.keyboard("[[m");
    await screen.findByRole("heading", { name: "Local work" });
    expect(window.location.hash).toBe("#/s/ses_same");
  });

  it("resumes after reopening, honors explicit links, and forgets a missing session", async () => {
    const a = machine("ses_a", "Local work");
    const b = machine("ses_b", "Remote work");
    const options = { connectorFor: (url: string) => (url === local.url ? a : b).server.connector };
    window.location.hash = "#/s/ses_a";
    const first = renderApp({ ...options, saved });
    await screen.findByRole("heading", { name: "Local work" });
    first.unmount();
    disposeServices(first.services);

    window.history.replaceState(null, "", "/");
    const again = renderApp(options);
    await screen.findByRole("heading", { name: "Local work" });
    again.unmount();
    disposeServices(again.services);

    window.history.replaceState(null, "", "#/settings/servers");
    const linked = renderApp(options);
    const user = userEvent.setup();
    await screen.findByRole("button", { name: "Use" });
    await user.click(await screen.findByRole("button", { name: "Use" }));
    expect(b.calls("session/subscribe")).toEqual([]);
    a.failing.set("session/subscribe", { code: ERROR_CODES.not_found, message: "Gone" });
    act(() => linked.services.servers.setCurrent(local.id));
    await waitFor(() => expect(window.location.hash).toBe("#/"));
    expect(a.calls("session/subscribe")).toHaveLength(3);
    act(() => linked.services.servers.setCurrent(remote.id));
    act(() => linked.services.servers.setCurrent(local.id));
    await within(screen.getByTestId("sidebar")).findByRole("link", { name: /Local work/ });
    expect(a.calls("session/subscribe")).toHaveLength(3);
  });
});
