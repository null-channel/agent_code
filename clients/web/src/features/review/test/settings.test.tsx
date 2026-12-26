// The settings pages: agents (state, capabilities, check again, permission rules note),
// access (hidden without the admin scope; tokens and pairing with it), telemetry (status,
// preview, log, reset, and the ask-first switch) and about.

import type { AgentInfo, TokenInfo } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { INIT_RESULT, type Received } from "../../../test/fake-server";
import { renderApp, savedServer } from "../../../test/render";
import { WHAT_IS_SENT } from "../settings/TelemetryPage";
import { recordedSession, type SessionServerOptions, sessionServer } from "./helpers";

function openSettings(page: string, options: SessionServerOptions) {
  const { server } = sessionServer(options);
  window.location.hash = `#/settings/${page}`;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return server;
}

function agent(over: Partial<AgentInfo>): AgentInfo {
  return {
    id: "mock",
    name: "Mock Agent",
    driver: "mock",
    availability: "available",
    capabilities: recordedSession().capabilities,
    config: [],
    models: [],
    ...over,
  };
}

describe("the Agents page", () => {
  it("shows each agent's state, what it can do, and the rules note; checks again", async () => {
    const reviewer = agent({
      id: "reviewer",
      name: "Reviewer",
      description: "Reviews a diff for bugs.",
      availability: "unauthenticated",
      permission_rules_enforced: false,
      probe: {
        installed: true,
        authenticated: false,
        message: "Run `mock login` and sign in there.",
        version: "1.2.3",
        config: [],
        models: [],
      },
      probed_at: "2026-01-01T00:00:00.000Z",
      capabilities: { ...recordedSession().capabilities, rewind: "none", cost: "none" },
    });
    const odd = agent({
      id: "odd",
      name: "Odd",
      availability: "warming_up",
      permission_rules_enforced: true,
    });
    const server = openSettings("agents", {
      agents: [reviewer, odd],
      handle: (req: Received) =>
        req.method === "agent/probe"
          ? {
              agent: {
                ...reviewer,
                availability: "available",
                probe: { ...reviewer.probe, authenticated: true, message: undefined },
                probed_at: "2026-01-02T00:00:00.000Z",
              },
            }
          : {},
    });
    const user = userEvent.setup();
    const card = await screen.findByRole("listitem", { name: "Reviewer" });
    expect(card.querySelector("[data-availability]")?.textContent).toBe("Not signed in");
    expect(card.textContent).toContain("mock login");
    expect(card.textContent).toContain("1.2.3");
    expect(card.textContent).toContain(
      "Cannot rewind its conversation: a revert restores files only",
    );
    expect(card.textContent).toContain("Reports no cost (it may be estimated from tokens)");
    expect(card.textContent).toContain("Runs subagents");
    const note = within(card).getByRole("note");
    expect(note.textContent).toContain("permission rules are not enforced by its driver");

    // An availability this version does not know is shown as it is.
    const other = screen.getByRole("listitem", { name: "Odd" });
    expect(other.querySelector("[data-availability]")?.textContent).toBe("warming_up");
    expect(other.querySelector('[data-rules="enforced"]')).not.toBeNull();
    expect(within(other).queryByRole("note")).toBeNull();

    await user.click(within(card).getByRole("button", { name: "Check again" }));
    await waitFor(() =>
      expect(card.querySelector("[data-availability]")?.textContent).toBe("Available"),
    );
    expect(server.requests("agent/probe")[0]?.params).toEqual(
      expect.objectContaining({ agent_id: "reviewer" }),
    );
    expect(card.textContent).not.toContain("mock login");
  });
});

const TOKENS: TokenInfo[] = [
  {
    id: "tok_0001",
    name: "laptop",
    scopes: ["read", "operate"],
    created_at: "2026-01-01T00:00:00.000Z",
    last_used_at: "2026-01-02T00:00:00.000Z",
  },
];

describe("the Access page", () => {
  it("is hidden without the admin scope and asks the server for nothing", async () => {
    const server = openSettings("access", { scopes: ["read", "operate"] });
    // Left out of the list, and its address says it is not available.
    expect(
      await screen.findByText('The "Access" page is not available with this connection.'),
    ).toBeTruthy();
    const nav = screen.getByRole("navigation", { name: "Settings" });
    expect(within(nav).queryByRole("link", { name: "Access" })).toBeNull();
    expect(within(nav).getByRole("link", { name: "Agents" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Create token" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Create pairing code" })).toBeNull();
    expect(server.requests("auth/token/list")).toHaveLength(0);
  });

  it("copies the active WSS proxy route separately from the pairing code", async () => {
    const url = "wss://work.example:8543/agent/ws";
    const { server } = sessionServer({
      handle: ({ method }) => (method === "auth/token/list" ? { tokens: [] } : {}),
    });
    const user = userEvent.setup();
    window.location.hash = "#/settings/access";
    renderApp({
      connectorFor: server.connectorFor,
      saved: [{ ...savedServer("act_private"), url }],
    });
    const panel = within(await screen.findByRole("region", { name: "Pairing" }));
    expect(panel.getByText(url)).toBeTruthy();
    expect(panel.getByText(/Port 8543/)).toBeTruthy();
    await user.click(panel.getByRole("button", { name: "Copy server address" }));
    expect(await navigator.clipboard.readText()).toBe(url);
    expect(server.requests("server/info")).toHaveLength(0);
  });

  it.each([
    ["192.168.1.20:7433", true, "wss://192.168.1.20:7433/ws"],
    ["192.168.1.20:443", true, "wss://192.168.1.20/ws"],
    ["[2001:db8::a]:7433", true, "wss://[2001:db8::a]:7433/ws"],
    ["0.0.0.0:8443", true, "wss://HOST:8443/ws"],
    ["[::]:443", true, "wss://HOST:443/ws"],
    ["127.0.0.1:7433", true, "The secure listener is local"],
    ["[::1]:7433", true, "The secure listener is local"],
    ["devbox:7433", false, "no secure WebSocket listener"],
    ["", false, "no secure WebSocket listener"],
  ] as const)(
    "explains phone access for listener %s with TLS %s",
    async (address, tls, expected) => {
      const { server } = sessionServer({
        handle: ({ method }) =>
          method === "server/info"
            ? {
                transports: [
                  { kind: "unix", address: "/tmp/agentcode.sock", tls: false },
                  ...(address ? [{ kind: "websocket", address, tls }] : []),
                ],
              }
            : { tokens: [] },
      });
      window.location.hash = "#/settings/access";
      renderApp({
        connectorFor: server.connectorFor,
        saved: [{ ...savedServer(), url: "wss://localhost:7433/ws" }],
      });
      const pairing = await screen.findByRole("region", { name: "Pairing" });
      await waitFor(() => expect(pairing.textContent).toContain(expected));
      expect(pairing.textContent).not.toContain("localhost");
      expect(pairing.textContent).toContain(
        expected.startsWith("wss://") ? `Port ${address.split(":").at(-1)}` : "No phone port",
      );
      expect(within(pairing).queryByRole("button", { name: "Copy server address" }) !== null).toBe(
        expected.startsWith("wss://") && !expected.includes("HOST"),
      );
    },
  );

  it("lists, creates (showing the secret once) and revokes tokens, and starts pairing", async () => {
    let tokens = [...TOKENS];
    const server = openSettings("access", {
      handle: (req: Received) => {
        switch (req.method) {
          case "auth/token/list":
            return { tokens };
          case "auth/token/create": {
            const token: TokenInfo = {
              id: "tok_0002",
              name: req.params.name as string,
              scopes: req.params.scopes as TokenInfo["scopes"],
              created_at: "2026-01-03T00:00:00.000Z",
            };
            tokens = [...tokens, token];
            return { token, secret: "act_secret_once" };
          }
          case "auth/token/revoke":
            tokens = tokens.filter((t) => t.id !== req.params.token_id);
            return {};
          case "auth/pair/start":
            return { code: "ABCD-1234", expires_at: "2026-01-03T00:05:00.000Z" };
          default:
            return {};
        }
      },
    });
    const user = userEvent.setup();
    const list = await screen.findByRole("region", { name: "Tokens" });
    await within(list).findByText("laptop");
    expect(list.textContent).toContain("read, operate");

    const form = screen.getByRole("region", { name: "New token" });
    expect(within(form).getByRole("button", { name: "Create token" })).toHaveProperty(
      "disabled",
      true,
    );
    await user.type(within(form).getByLabelText("Name"), "ci");
    await user.click(within(form).getByRole("checkbox", { name: /^operate/ }));
    await user.click(within(form).getByRole("checkbox", { name: /^admin/ }));
    await user.click(within(form).getByRole("button", { name: "Create token" }));
    const shown = await within(form).findByRole("status");
    expect(shown.textContent).toContain("act_secret_once");
    expect(shown.textContent).toContain("only time it is shown");
    expect(server.requests("auth/token/create")[0]?.params).toEqual(
      expect.objectContaining({ name: "ci", scopes: ["read", "admin"] }),
    );
    expect(server.requests("auth/token/create")[0]?.params).not.toHaveProperty("expires_at");
    await within(list).findByText("ci");
    await user.click(within(shown).getByRole("button", { name: "Done" }));
    expect(screen.queryByText("act_secret_once")).toBeNull();

    await user.click(within(list).getByRole("button", { name: "Revoke laptop" }));
    const dialog = await screen.findByRole("dialog", { name: "Revoke laptop?" });
    await user.click(within(dialog).getByRole("button", { name: "Revoke" }));
    await waitFor(() => expect(within(list).queryByText("laptop")).toBeNull());
    expect(server.requests("auth/token/revoke")[0]?.params).toEqual(
      expect.objectContaining({ token_id: "tok_0001" }),
    );

    const pairing = screen.getByRole("region", { name: "Pairing" });
    await user.selectOptions(within(pairing).getByLabelText("Code valid for"), "900");
    await user.click(within(pairing).getByRole("button", { name: "Create pairing code" }));
    const code = await within(pairing).findByRole("status");
    expect(code.textContent).toContain("ABCD-1234");
    expect(code.textContent).toContain("Works once, until");
    expect(server.requests("auth/pair/start")[0]?.params).toEqual(
      expect.objectContaining({ scopes: ["read", "operate"], ttl_secs: 900 }),
    );
  });
});

describe("the Telemetry page", () => {
  function telemetry(scopes?: SessionServerOptions["scopes"]) {
    let enabled = false;
    let id = "8c1f";
    const status = () => ({
      enabled,
      reason: enabled ? "turned on with telemetry/set" : "off by default",
      ...(enabled ? { endpoint: "https://telemetry.invalid/v1" } : {}),
    });
    return openSettings("telemetry", {
      ...(scopes !== undefined ? { scopes } : {}),
      handle: (req: Received) => {
        switch (req.method) {
          case "telemetry/status":
            return status();
          case "telemetry/preview":
            return { report: { schema: 1, install_id: id, day: "2026-12-02" } };
          case "telemetry/log":
            return req.params.cursor === undefined
              ? {
                  items: [
                    {
                      sent_at: "2026-12-01T03:00:00.000Z",
                      report: { schema: 1, day: "2026-11-30" },
                    },
                  ],
                  next_cursor: "older",
                }
              : {
                  items: [
                    {
                      sent_at: "2026-11-30T03:00:00.000Z",
                      report: { schema: 1, day: "2026-11-29" },
                    },
                  ],
                };
          case "telemetry/set":
            enabled = req.params.enabled as boolean;
            return status();
          case "telemetry/reset_id":
            id = "9d20";
            return status();
          default:
            return {};
        }
      },
    });
  }

  it("shows the status and why, the preview and the log", async () => {
    const server = telemetry();
    const user = userEvent.setup();
    const status = await screen.findByRole("region", { name: "Status" });
    await within(status).findByText("off by default");
    expect(status.querySelector("[data-telemetry]")?.textContent).toBe("Off");
    expect(status.textContent).toContain("None configured: nothing is sent");
    expect(status.textContent).toContain("Never");
    const preview = screen.getByRole("region", { name: "Preview" });
    await waitFor(() => expect(preview.textContent).toContain('"install_id": "8c1f"'));
    const log = screen.getByRole("region", { name: "Log" });
    await waitFor(() => expect(log.textContent).toContain('"day": "2026-11-30"'));
    await user.click(within(log).getByRole("button", { name: "Show older reports" }));
    await waitFor(() => expect(log.textContent).toContain('"day": "2026-11-29"'));
    expect(server.requests("telemetry/log")[1]?.params).toEqual(
      expect.objectContaining({ cursor: "older" }),
    );
  });

  it("asks first before turning it on, saying in one sentence what is sent", async () => {
    const server = telemetry();
    const user = userEvent.setup();
    const status = await screen.findByRole("region", { name: "Status" });
    await user.click(await within(status).findByRole("button", { name: "Turn on…" }));
    let dialog = await screen.findByRole("dialog", { name: "Turn telemetry on?" });
    expect(within(dialog).getByTestId("telemetry-what").textContent).toBe(WHAT_IS_SENT);
    // One sentence.
    expect(WHAT_IS_SENT.split(/[.!?](\s|$)/).filter((s) => s.trim() !== "")).toHaveLength(1);
    await user.click(within(dialog).getByRole("button", { name: "No" }));
    expect(server.requests("telemetry/set")).toHaveLength(0);
    expect(status.querySelector("[data-telemetry]")?.textContent).toBe("Off");

    await user.click(within(status).getByRole("button", { name: "Turn on…" }));
    dialog = await screen.findByRole("dialog", { name: "Turn telemetry on?" });
    await user.click(within(dialog).getByRole("button", { name: "Turn on" }));
    await waitFor(() => expect(status.querySelector("[data-telemetry]")?.textContent).toBe("On"));
    expect(server.requests("telemetry/set")[0]?.params).toEqual(
      expect.objectContaining({ enabled: true }),
    );
    expect(status.textContent).toContain("turned on with telemetry/set");

    // Turning it off asks too.
    await user.click(within(status).getByRole("button", { name: "Turn off…" }));
    dialog = await screen.findByRole("dialog", { name: "Turn telemetry off?" });
    await user.click(within(dialog).getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(status.querySelector("[data-telemetry]")?.textContent).toBe("Off"));
    expect(server.requests("telemetry/set")[1]?.params).toEqual(
      expect.objectContaining({ enabled: false }),
    );

    // Resetting the install id asks, then the preview shows the new one.
    await user.click(within(status).getByRole("button", { name: "Reset install id…" }));
    dialog = await screen.findByRole("dialog", { name: "Reset the install id?" });
    await user.click(within(dialog).getByRole("button", { name: "Reset" }));
    const preview = screen.getByRole("region", { name: "Preview" });
    await waitFor(() => expect(preview.textContent).toContain('"install_id": "9d20"'));
    expect(server.requests("telemetry/reset_id")).toHaveLength(1);
  });

  it("offers no switch and no reset without the admin scope", async () => {
    telemetry(["read", "operate"]);
    const status = await screen.findByRole("region", { name: "Status" });
    await within(status).findByText("off by default");
    expect(within(status).queryByRole("button", { name: "Turn on…" })).toBeNull();
    expect(within(status).queryByRole("button", { name: "Reset install id…" })).toBeNull();
    expect(status.textContent).toContain("need the admin scope");
  });
});

describe("the About page", () => {
  it("shows the versions, the protocol and the licence", async () => {
    openSettings("about", {
      handle: (req: Received) =>
        req.method === "server/info"
          ? {
              server: { id: "srv_0001", name: "devbox", version: "0.1.0" },
              protocol: 1,
              started_at: "2026-01-01T00:00:00.000Z",
              transports: [{ kind: "websocket", address: "127.0.0.1:7433", tls: false }],
              config_dir: "/home/user/.config/agentcode",
              data_dir: "/home/user/.local/share/agentcode",
            }
          : {},
    });
    await screen.findByText("127.0.0.1:7433", { exact: false });
    expect(document.querySelector('[data-about="web-version"]')?.textContent).toBe(
      "agentcode web 0.1.0",
    );
    expect(document.querySelector('[data-about="server-version"]')?.textContent).toBe(
      "devbox · agentcode 0.1.0",
    );
    expect(document.querySelector('[data-about="protocol"]')?.textContent).toBe("1");
    expect(document.querySelector('[data-about="licence"]')?.textContent).toContain("MIT");
    // A server that does not say when it was built gets no such line.
    expect(document.querySelector('[data-about="server-built"]')).toBeNull();
  });

  it("says when the server's program was built, when the server says", async () => {
    const { server } = sessionServer({});
    server.handshake = () => ({
      ...INIT_RESULT,
      server: { ...INIT_RESULT.server, built_at: "2026-12-04T23:10:00.000Z" },
    });
    window.location.hash = "#/settings/about";
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    const built = await waitFor(() => {
      const el = document.querySelector('[data-about="server-built"] time');
      expect(el).not.toBeNull();
      return el as HTMLElement;
    });
    expect(built.getAttribute("datetime")).toBe("2026-12-04T23:10:00.000Z");
    expect(built.textContent).toContain("2026");
  });
});
