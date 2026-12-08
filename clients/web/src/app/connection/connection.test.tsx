// The connection flow: adding a server with a token or a pairing code, a refused token,
// the stored token refused at start-up, and the status while reconnecting. The status is
// read where it is shown, on Settings > Connection, which every test here starts on.

import { ERROR_CODES } from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { FakeServer, INIT_RESULT, rpcError } from "../../test/fake-server";
import { renderApp, savedServer } from "../../test/render";

const STORAGE_KEY = "agentcode.web.servers.v1";

function stored(): { servers: { url: string; token?: string; name: string }[]; currentId: string } {
  return JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? "null");
}

/** A server that accepts one token and redeems one pairing code for another. */
function authServer(): FakeServer {
  const server = new FakeServer();
  server.handshake = (req) => {
    if (req.method === "auth/pair/redeem") {
      if (req.params.code !== "PAIR-1234") {
        throw rpcError(ERROR_CODES.unauthenticated, "invalid pairing code");
      }
      return {
        secret: "act_paired",
        token: {
          id: "tok_0002",
          name: "agentcode.web",
          scopes: ["read", "operate"],
          created_at: "2026-01-01T00:00:00.000Z",
        },
      };
    }
    const token = req.params.token;
    if (token !== "act_good" && token !== "act_paired") {
      throw rpcError(ERROR_CODES.unauthenticated, "unknown token");
    }
    return INIT_RESULT;
  };
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects: [] };
      case "agent/list":
        return { agents: [] };
      case "session/list":
        return { items: [] };
      default:
        return {};
    }
  };
  return server;
}

beforeEach(() => {
  window.history.replaceState(null, "", "#/settings/servers");
});

/** The current server's connection status, on Settings > Connection. */
function indicator(): HTMLElement {
  return screen.getByTestId("connection-state");
}

async function openAddDialog(user: ReturnType<typeof userEvent.setup>) {
  const banner = await screen.findByRole("status");
  await user.click(within(banner).getByRole("button", { name: "Add server" }));
  return screen.findByRole("dialog", { name: "Add a server" });
}

describe("connecting", () => {
  it("shows the selected remote as connecting until its handshake answers", async () => {
    const local = authServer();
    const remote = new FakeServer();
    remote.handshake = () => undefined;
    const user = userEvent.setup();
    renderApp({
      saved: [savedServer("act_good"), { id: "remote", name: "Remote", url: "ssh://remote" }],
      connectorFor: (url) => (url === "ssh://remote" ? remote.connector : local.connector),
    });
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));
    await user.click(screen.getByRole("button", { name: "Use" }));
    expect(indicator().title).toBe("Connecting to Remote…");
    expect(indicator().dataset.state).toBe("connecting");

    await waitFor(() => expect(remote.requests("initialize")).toHaveLength(1));
    remote.send({ jsonrpc: "2.0", id: remote.requests("initialize")[0]?.id, result: INIT_RESULT });
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));
  });

  it("keeps a silent handshake in the connecting state until it times out", async () => {
    vi.useFakeTimers();
    try {
      const remote = new FakeServer();
      remote.handshake = () => undefined;
      renderApp({ saved: [savedServer()], connectorFor: remote.connectorFor });
      await act(() => vi.advanceTimersByTimeAsync(9_999));
      expect(indicator().dataset.state).toBe("connecting");
      await act(() => vi.advanceTimersByTimeAsync(1));
      expect(indicator().dataset.state).toBe("disconnected");
      expect(indicator().title).toMatch(/timed out/i);
    } finally {
      vi.useRealTimers();
    }
  });

  it("adds a server with a token and keeps the token only in local storage", async () => {
    const server = authServer();
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor });
    expect(screen.getByText("Add a server to start.")).toBeTruthy();

    const dialog = await openAddDialog(user);
    await user.type(within(dialog).getByLabelText("Server address"), "devbox.test:7433");
    await user.type(within(dialog).getByLabelText("Token"), "act_good");
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));
    expect(indicator().textContent).toContain("Connected to devbox");

    const s = stored();
    expect(s.servers).toEqual([
      expect.objectContaining({
        url: "ws://devbox.test:7433/ws",
        token: "act_good",
        name: "devbox",
      }),
    ]);
    // Every connection went to the normalised URL; the token never went into one.
    expect(new Set(server.urls)).toEqual(new Set(["ws://devbox.test:7433/ws"]));
    expect(server.urls.join(" ")).not.toContain("act_");
    expect(window.location.href).not.toContain("act_");
    expect(server.requests("initialize").every((r) => r.params.token === "act_good")).toBe(true);
  });

  it("redeems a pairing code for a token", async () => {
    const server = authServer();
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor });

    const dialog = await openAddDialog(user);
    await user.type(within(dialog).getByLabelText("Server address"), "https://devbox.test:7433");
    await user.click(within(dialog).getByLabelText("A pairing code"));
    await user.type(within(dialog).getByLabelText("Pairing code"), "PAIR-1234");
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));
    expect(server.requests("auth/pair/redeem")).toHaveLength(1);
    expect(server.requests("auth/pair/redeem")[0]?.params.code).toBe("PAIR-1234");
    expect(stored().servers[0]).toEqual(
      expect.objectContaining({ url: "wss://devbox.test:7433/ws", token: "act_paired" }),
    );
    // The app's own connection uses the redeemed token, not the code.
    const last = server.requests("initialize").at(-1);
    expect(last?.params.token).toBe("act_paired");
  });

  it("reports a refused token in the dialog and saves nothing", async () => {
    const server = authServer();
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor });

    const dialog = await openAddDialog(user);
    await user.type(within(dialog).getByLabelText("Server address"), "ws://devbox.test:7433");
    await user.type(within(dialog).getByLabelText("Token"), "act_wrong");
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));

    const alert = await within(dialog).findByRole("alert");
    expect(alert.textContent).toContain("unknown token");
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it("reports a refused pairing code", async () => {
    const server = authServer();
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor });
    const dialog = await openAddDialog(user);
    await user.type(within(dialog).getByLabelText("Server address"), "ws://devbox.test:7433");
    await user.click(within(dialog).getByLabelText("A pairing code"));
    await user.type(within(dialog).getByLabelText("Pairing code"), "WRONG");
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));
    expect((await within(dialog).findByRole("alert")).textContent).toContain(
      "invalid pairing code",
    );
  });

  it("refuses a URL carrying credentials", async () => {
    const server = authServer();
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor });
    const dialog = await openAddDialog(user);
    await user.type(
      within(dialog).getByLabelText("Server address"),
      "ws://devbox.test:7433/ws?token=act_good",
    );
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));
    expect(await within(dialog).findByText(/without a token/)).toBeTruthy();
    expect(server.urls).toEqual([]);
  });

  it("shows why a stored token was refused, with retry and a way to change it", async () => {
    const server = authServer();
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_revoked")] });

    const banner = await screen.findByText(/Disconnected from devbox: unknown token/);
    expect(banner).toBeTruthy();
    expect(indicator().dataset.state).toBe("disconnected");

    const before = server.connections.length;
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(server.connections.length).toBeGreaterThan(before));

    await user.click(
      within(await screen.findByRole("status")).getByRole("button", { name: "Change token" }),
    );
    const dialog = await screen.findByRole("dialog", { name: "Connect to devbox" });
    await user.type(within(dialog).getByLabelText("Token"), "act_good");
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));
    expect(stored().servers[0]?.token).toBe("act_good");
    expect(screen.queryByText(/Disconnected/)).toBeNull();
  });
});

describe("the server dialog", () => {
  it("saves nothing when cancelled while the server is being checked", async () => {
    const server = authServer();
    // Hold `initialize` until the test releases it.
    let release: (() => void) | undefined;
    const answer = server.handshake;
    server.handshake = (req) => {
      if (req.method !== "initialize") return answer(req);
      release = () => server.send({ jsonrpc: "2.0", id: req.id, result: answer(req) });
      return undefined;
    };
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor });

    const dialog = await openAddDialog(user);
    await user.type(within(dialog).getByLabelText("Server address"), "ws://devbox.test:7433");
    await user.type(within(dialog).getByLabelText("Token"), "act_good");
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));
    await waitFor(() => expect(release).toBeDefined());
    const checking = server.current;
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    // The check's connection is closed at once.
    await waitFor(() => expect(checking?.state).not.toBe("open"));
    release?.();
    await new Promise((r) => setTimeout(r, 30));
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    expect(screen.getByText("Add a server to start.")).toBeTruthy();
  });

  it("keeps the saved token when it is left empty while editing a server", async () => {
    const server = authServer();
    const user = userEvent.setup();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));

    await user.click(screen.getByRole("link", { name: "Settings" }));
    await user.click(await screen.findByRole("button", { name: "Change token" }));
    const dialog = await screen.findByRole("dialog", { name: "Connect to devbox" });
    await user.clear(within(dialog).getByLabelText("Name"));
    await user.type(within(dialog).getByLabelText("Name"), "renamed");
    await user.click(within(dialog).getByRole("button", { name: "Connect" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(stored().servers[0]).toEqual(
      expect.objectContaining({ name: "renamed", token: "act_good" }),
    );
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));
    expect(server.requests("initialize").every((r) => r.params.token === "act_good")).toBe(true);
  });
});

describe("reconnecting", () => {
  it("shows the reason and the retry while the connection is down, and recovers", async () => {
    const server = authServer();
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));

    // Refuse new connections for a while, then drop the live one.
    server.refuse = new Error("connection refused");
    server.drop();
    const banner = await screen.findByRole("status");
    await waitFor(() => expect(banner.textContent).toMatch(/Disconnected from devbox: .*Retrying/));
    expect(within(banner).getByRole("button", { name: "Retry now" })).toBeTruthy();
    await waitFor(() => expect(banner.textContent).toContain("connection refused"));

    server.refuse = undefined;
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"), { timeout: 3000 });
    expect(screen.queryByText(/Disconnected from devbox/)).toBeNull();
    // The feed was loaded again on the new connection.
    expect(server.requests("server/subscribe").length).toBeGreaterThanOrEqual(2);
  });
});

describe("the page's own server", () => {
  it("is offered first and used by default", async () => {
    const server = authServer();
    server.handshake = () => INIT_RESULT;
    const { services } = renderApp({
      connectorFor: server.connectorFor,
      pageServer: { url: "ws://localhost:7433/ws", name: "localhost:7433" },
      saved: [savedServer("act_good")],
      currentId: "page",
    });
    await waitFor(() => expect(indicator().dataset.state).toBe("connected"));
    expect(server.urls[0]).toBe("ws://localhost:7433/ws");
    expect(services.servers.getSnapshot().servers.map((x) => x.id)).toEqual(["page", "s_test"]);
  });
});
