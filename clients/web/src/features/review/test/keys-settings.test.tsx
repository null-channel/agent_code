// The Vim keys of this feature's settings pages (docs/keyboard.md 3.9): rows wrap the
// controls, so `j` and `k` go from control to control and never put the caret in a field, `i`
// types into the row's field, Enter and Space act on the control; and `:telemetry` (3.10),
// whose `on` and `off` go through the page's own confirmation.

import type { AgentInfo, TokenInfo } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { Received } from "../../../test/fake-server";
import { renderApp, savedServer } from "../../../test/render";
import { telemetryRequests } from "../shared/requests";
import { recordedSession, type SessionServerOptions, sessionServer } from "./helpers";

afterEach(() => telemetryRequests.done());

type User = ReturnType<typeof userEvent.setup>;
const active = () => document.activeElement as HTMLElement;
const activeRow = () => active().getAttribute("data-keys-row");
const message = () => screen.getByTestId("key-message").textContent;

function openSettings(page: string, options: SessionServerOptions = {}) {
  const { server } = sessionServer(options);
  window.location.hash = `#/settings/${page}`;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return server;
}

const activePane = () => active().closest("[data-keys-pane]")?.getAttribute("data-keys-pane");

/**
 * `j` until the cursor is on the row `id` of the page (at most 40 rows). From outside the
 * page the first `j` is in the list of pages, on the shown page's entry, and `l` goes in.
 */
async function jTo(user: User, id: string) {
  if (activePane() !== "settings-page") {
    await user.keyboard("j");
    expect(activePane()).toBe("settings-pages");
    expect(active().querySelector("[aria-current=page]")).not.toBeNull();
    await user.keyboard("l");
    await waitFor(() => expect(activePane()).toBe("settings-page"));
  }
  for (let i = 0; i < 40 && activeRow() !== id; i++) await user.keyboard("j");
  expect(activeRow()).toBe(id);
}

describe("the Agents page's rows", () => {
  it("one row per agent; Enter and Space check it again", async () => {
    const mock: AgentInfo = {
      id: "mock",
      name: "Mock Agent",
      driver: "mock",
      availability: "available",
      capabilities: recordedSession().capabilities,
      config: [],
      models: [],
    };
    const server = openSettings("agents", {
      agents: [mock, { ...mock, id: "two", name: "Two" }],
      handle: (req) =>
        req.method === "agent/probe" ? { agent: { ...mock, id: req.params.agent_id } } : {},
    });
    await screen.findByRole("listitem", { name: "Two" });
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await jTo(user, "agent:mock");
    await user.keyboard("j");
    expect(activeRow()).toBe("agent:two");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(server.requests("agent/probe")).toHaveLength(1));
    expect(server.requests("agent/probe")[0]?.params).toEqual({ agent_id: "two" });
    await user.keyboard("k ");
    await waitFor(() => expect(server.requests("agent/probe")).toHaveLength(2));
    expect(server.requests("agent/probe")[1]?.params).toEqual({ agent_id: "mock" });
    expect(activeRow()).toBe("agent:mock");
  });
});

describe("the Access page's rows", () => {
  it("j and k pass over the fields; i types into one; Space ticks a box; Enter submits", async () => {
    const token: TokenInfo = {
      id: "tok_1",
      name: "laptop",
      scopes: ["read"],
      created_at: "2026-01-01T00:00:00.000Z",
    };
    const server = openSettings("access", {
      handle: (req) => {
        if (req.method === "auth/token/list") return { tokens: [token] };
        if (req.method === "auth/token/create") {
          return { token: { ...token, id: "tok_2", name: "box" }, secret: "s3cret" };
        }
        return {};
      },
    });
    await screen.findByText("laptop");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await jTo(user, "token:tok_1");
    // Enter on a token asks before revoking.
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Revoke laptop?" });
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(dialog.isConnected).toBe(false);
    expect(server.requests("auth/token/revoke")).toHaveLength(0);

    await user.keyboard("j");
    expect(activeRow()).toBe("token-name");
    // j moves on without putting the caret in the field.
    await user.keyboard("j");
    expect(activeRow()).toBe("token-scope:read");
    await user.keyboard("k");
    expect(activeRow()).toBe("token-name");
    await user.keyboard("ibox");
    expect(active()).toBe(screen.getByLabelText("Name"));
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("box");
    await user.keyboard("{Escape}");
    expect(activeRow()).toBe("token-name");
    await user.keyboard("jjj");
    expect(activeRow()).toBe("token-scope:admin");
    const admin = within(screen.getByRole("region", { name: "New token" })).getByRole("checkbox", {
      name: /^admin/,
    }) as HTMLInputElement;
    expect(admin.checked).toBe(false);
    await user.keyboard(" ");
    expect(admin.checked).toBe(true);
    expect(activeRow()).toBe("token-scope:admin");
    // Enter on a list's row gives it the focus, for its own keys.
    await user.keyboard("j{Enter}");
    expect(active()).toBe(screen.getByLabelText("Expires"));
    await user.keyboard("{Escape}");
    await jTo(user, "token-create");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(server.requests("auth/token/create")).toHaveLength(1));
    expect(server.requests("auth/token/create")[0]?.params).toEqual(
      expect.objectContaining({ name: "box", scopes: ["read", "operate", "admin"] }),
    );
    // The secret is a row; yy copies it.
    await screen.findByText("s3cret");
    await user.keyboard("gg");
    await jTo(user, "secret:Token secret");
    await user.keyboard("yy");
    await waitFor(() => expect(message()).toBe("Copied"));
    expect(await navigator.clipboard.readText()).toBe("s3cret");
  });
});

describe("the Telemetry and About pages' rows", () => {
  function telemetry(scopes?: SessionServerOptions["scopes"]) {
    let enabled = false;
    const status = () => ({ enabled, reason: enabled ? "on" : "off by default" });
    return openSettings("telemetry", {
      ...(scopes !== undefined ? { scopes } : {}),
      handle: (req: Received) => {
        switch (req.method) {
          case "telemetry/status":
            return status();
          case "telemetry/preview":
            return { report: { schema: 1 } };
          case "telemetry/log":
            return { items: [{ sent_at: "2026-12-01T03:00:00.000Z", report: { day: "x" } }] };
          case "telemetry/set":
            enabled = req.params.enabled as boolean;
            return status();
          default:
            return {};
        }
      },
    });
  }

  it("Telemetry: the status, the switch, the preview and the log are rows", async () => {
    const server = telemetry();
    await screen.findByRole("button", { name: "Turn on…" });
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await jTo(user, "telemetry-status");
    await user.keyboard("j");
    expect(activeRow()).toBe("telemetry-switch");
    await user.keyboard(" ");
    const dialog = await screen.findByRole("dialog", { name: "Turn telemetry on?" });
    await user.click(within(dialog).getByRole("button", { name: "No" }));
    expect(server.requests("telemetry/set")).toHaveLength(0);
    await jTo(user, "telemetry-preview");
    await user.keyboard("yy");
    await waitFor(() => expect(message()).toBe("Copied"));
    expect(await navigator.clipboard.readText()).toBe('{\n  "schema": 1\n}');
    await jTo(user, "log:0");
    const details = active().querySelector("details") as HTMLDetailsElement;
    expect(details.open).toBe(false);
    await user.keyboard("{Enter}");
    expect(details.open).toBe(true);
  });

  it(":telemetry goes to a part; on and off ask, as the page's button does", async () => {
    const server = telemetry();
    await screen.findByRole("button", { name: "Turn on…" });
    const user = userEvent.setup();
    await user.keyboard(":telemetry {Tab}");
    expect(
      within(screen.getByTestId("command-completions"))
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["status", "preview", "log", "on", "off"]);
    await user.clear(screen.getByTestId("command-line"));
    await user.keyboard("telemetry preview{Enter}");
    await waitFor(() => expect(activeRow()).toBe("telemetry-preview"));
    await user.keyboard(":telemetry log{Enter}");
    await waitFor(() => expect(activeRow()).toBe("telemetry-log"));
    await user.keyboard(":telemetry off{Enter}");
    expect(message()).toBe("Telemetry is already off");
    expect(screen.queryByRole("dialog")).toBeNull();

    await user.keyboard(":telemetry on{Enter}");
    let dialog = await screen.findByRole("dialog", { name: "Turn telemetry on?" });
    // Nothing is turned on until the person says so.
    await user.keyboard("{Enter}");
    expect(server.requests("telemetry/set")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Turn on" }));
    await waitFor(() => expect(server.requests("telemetry/set")).toHaveLength(1));

    // From another page: there, then the same question.
    window.location.hash = "#/usage";
    await screen.findByRole("heading", { name: "Usage" });
    await user.keyboard(":telemetry off{Enter}");
    dialog = await screen.findByRole("dialog", { name: "Turn telemetry off?" });
    expect(window.location.hash).toBe("#/settings/telemetry");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(server.requests("telemetry/set")).toHaveLength(1);
    expect(activeRow()).toBe("telemetry-status");
  });

  it(":telemetry on without the admin scope says so and asks nothing", async () => {
    telemetry(["read", "operate"]);
    await screen.findByText("off by default");
    const user = userEvent.setup();
    await user.keyboard(":telemetry on{Enter}");
    await waitFor(() =>
      expect(message()).toBe("Turning telemetry on or off needs the admin scope"),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("About: each line is a row whose yy copies its value", async () => {
    openSettings("about", {
      handle: (req) =>
        req.method === "server/info"
          ? {
              protocol: 1,
              started_at: "2026-01-01T00:00:00.000Z",
              transports: [],
              config_dir: "/etc/agentcode",
              data_dir: "/var/lib/agentcode",
            }
          : {},
    });
    await screen.findByText("/var/lib/agentcode");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await jTo(user, "data");
    await user.keyboard("yy");
    await waitFor(() => expect(message()).toBe("Copied"));
    expect(await navigator.clipboard.readText()).toBe("/var/lib/agentcode");
    await user.keyboard("j");
    expect(activeRow()).toBe("licence");
  });
});
