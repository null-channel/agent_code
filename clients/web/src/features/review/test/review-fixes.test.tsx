// Behaviour found missing in review: settings pages load again after a reconnect (and follow
// a switch to another server), the rows behind the "no model" group, a drill-down answer
// that arrives late, agents not yet checked, and a revert dialog that cannot be closed while
// the revert runs.

import type { AgentInfo, UsageRow } from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Received } from "../../../test/fake-server";
import { renderApp } from "../../../test/render";
import { drillDownOf } from "../usage/period";
import { makeTurn, recordedSession, sessionServer } from "./helpers";

const A = { id: "s_a", name: "alpha", url: "ws://alpha.test:7433/ws" };
const B = { id: "s_b", name: "beta", url: "ws://beta.test:7433/ws" };

/** Two scripted servers with their own ids; the app starts on the first. */
function twoServers(handle: (server: "a" | "b", req: Received) => unknown, hash: string) {
  const a = sessionServer({ handle: (req) => handle("a", req) }).server;
  const b = sessionServer({ handle: (req) => handle("b", req) }).server;
  const initA = a.handshake;
  a.handshake = (req) => ({
    ...(initA(req) as object),
    server: { id: "srv_a", name: "alpha", version: "0.1.0" },
  });
  const initB = b.handshake;
  b.handshake = (req) => ({
    ...(initB(req) as object),
    server: { id: "srv_b", name: "beta", version: "0.1.0" },
  });
  window.location.hash = hash;
  const app = renderApp({
    connectorFor: (url) => (url.includes("beta") ? b.connectorFor(url) : a.connectorFor(url)),
    saved: [A, B],
    currentId: "s_a",
  });
  return { a, b, app };
}

describe("switching to another server", () => {
  it("reloads the Access page's tokens from the new server", async () => {
    const { b, app } = twoServers(
      (server, req) =>
        req.method === "auth/token/list"
          ? {
              tokens: [
                {
                  id: `tok_${server}`,
                  name: `token of ${server}`,
                  scopes: ["read"],
                  created_at: "2026-01-01T00:00:00.000Z",
                },
              ],
            }
          : {},
      "#/settings/access",
    );
    expect(await screen.findByText("token of a")).toBeTruthy();
    act(() => app.services.servers.setCurrent("s_b"));
    expect(await screen.findByText("token of b")).toBeTruthy();
    expect(screen.queryByText("token of a")).toBeNull();
    expect(screen.getByRole("heading", { name: "Tokens of beta" })).toBeTruthy();
    expect(b.requests("auth/token/list")).toHaveLength(1);
  });

  it("reloads the usage totals and the telemetry status from the new server", async () => {
    const { app } = twoServers((server, req) => {
      if (req.method === "usage/summary") {
        return {
          groups: [{ key: `agent_${server}`, turns: 1, usage: {} }],
          total: { key: "", turns: 1, usage: {} },
        };
      }
      if (req.method === "telemetry/status") {
        return { enabled: server === "b", reason: `reason of ${server}` };
      }
      if (req.method === "telemetry/preview") return { report: {} };
      if (req.method === "telemetry/log") return { items: [] };
      return {};
    }, "#/usage");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Agent" }));
    expect(await screen.findByText("agent_a")).toBeTruthy();
    act(() => app.services.servers.setCurrent("s_b"));
    expect(await screen.findByText("agent_b")).toBeTruthy();
    expect(screen.queryByText("agent_a")).toBeNull();

    act(() => {
      window.location.hash = "#/settings/telemetry";
    });
    expect(await screen.findByText("reason of b")).toBeTruthy();
    act(() => app.services.servers.setCurrent("s_a"));
    expect(await screen.findByText("reason of a")).toBeTruthy();
    expect(screen.queryByText("reason of b")).toBeNull();
  });
});

describe("a reconnect", () => {
  it("loads the Access page's tokens again when they failed while disconnected", async () => {
    let fail = true;
    const { server } = sessionServer({
      handle: (req) => {
        if (req.method !== "auth/token/list") return {};
        if (fail) throw { code: -32603, message: "the server is shutting down" };
        return {
          tokens: [
            { id: "tok_1", name: "laptop", scopes: ["read"], created_at: "2026-01-01T00:00:00Z" },
          ],
        };
      },
    });
    window.location.hash = "#/settings/access";
    renderApp({ connectorFor: server.connectorFor, saved: [A] });
    expect((await screen.findByRole("alert")).textContent).toContain("shutting down");
    fail = false;
    act(() => server.drop());
    expect(await screen.findByText("laptop")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

const ROW: UsageRow = {
  turn_id: "trn_0001",
  session_id: "ses_0001",
  project_id: "prj_0001",
  agent_id: "mock",
  driver: "mock",
  purpose: "turn",
  started_at: "2026-01-01T00:00:00.000Z",
  usage: {},
};

describe("the usage drill-down", () => {
  it("lists the rows without a model behind the empty model group", async () => {
    expect(drillDownOf("model", "", {})).toEqual({ withoutModel: true });
    const { server } = sessionServer({
      handle: (req) => {
        if (req.method === "usage/summary") {
          return {
            groups: [
              { key: "", turns: 1, usage: {} },
              { key: "m1", turns: 1, usage: {} },
            ],
            total: { key: "", turns: 2, usage: {} },
          };
        }
        if (req.method === "usage/turns") {
          return {
            items: [
              { ...ROW, turn_id: "trn_0001", model: "m1" },
              { ...ROW, turn_id: "trn_0002" },
            ],
          };
        }
        return {};
      },
    });
    window.location.hash = "#/usage";
    renderApp({ connectorFor: server.connectorFor, saved: [A] });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Model" }));
    await user.click(await screen.findByRole("button", { name: "Not reported: show the turns" }));
    const panel = await screen.findByRole("region", { name: "Turns behind Not reported" });
    await waitFor(() => expect(panel.querySelector('[data-turn="trn_0002"]')).not.toBeNull());
    expect(panel.querySelector('[data-turn="trn_0001"]')).toBeNull();
    const params = server.requests("usage/turns")[0]?.params ?? {};
    expect(params).not.toHaveProperty("withoutModel");
    expect(params).not.toHaveProperty("filter");
  });

  it("drops a page of rows that arrives after another group was opened", async () => {
    let held: Received | null = null;
    const { server } = sessionServer({
      handle: (req) => {
        if (req.method === "usage/summary") {
          return {
            groups: [
              { key: "x", label: "Agent X", turns: 1, usage: {} },
              { key: "y", label: "Agent Y", turns: 1, usage: {} },
            ],
            total: { key: "", turns: 2, usage: {} },
          };
        }
        if (req.method === "usage/turns") {
          const agent = (req.params.filter as { agent_id: string }).agent_id;
          if (req.params.cursor !== undefined) {
            held = req; // answered later, by hand
            return undefined;
          }
          return {
            items: [{ ...ROW, turn_id: `trn_${agent}`, agent_id: agent }],
            next_cursor: "more",
          };
        }
        return {};
      },
    });
    window.location.hash = "#/usage";
    renderApp({ connectorFor: server.connectorFor, saved: [A] });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Agent" }));
    await user.click(await screen.findByRole("button", { name: "Agent X: show the turns" }));
    let panel = await screen.findByRole("region", { name: "Turns behind Agent X" });
    await user.click(await within(panel).findByRole("button", { name: "Load older turns" }));
    await waitFor(() => expect(held).not.toBeNull());

    await user.click(screen.getByRole("button", { name: "Agent Y: show the turns" }));
    panel = await screen.findByRole("region", { name: "Turns behind Agent Y" });
    await waitFor(() => expect(panel.querySelector('[data-turn="trn_y"]')).not.toBeNull());

    // The older page of Agent X arrives now.
    act(() =>
      server.send({
        jsonrpc: "2.0",
        id: (held as unknown as Received).id,
        result: { items: [{ ...ROW, turn_id: "trn_x_old", agent_id: "x" }] },
      }),
    );
    await new Promise((r) => setTimeout(r, 20));
    expect(panel.querySelector('[data-turn="trn_y"]')).not.toBeNull();
    expect(panel.querySelector('[data-turn="trn_x"]')).toBeNull();
    expect(panel.querySelector('[data-turn="trn_x_old"]')).toBeNull();
  });
});

describe("an agent not checked yet", () => {
  it("says what it can do is not known, instead of listing everything as missing", async () => {
    const caps = recordedSession().capabilities;
    const unchecked: AgentInfo = {
      id: "fresh",
      name: "Fresh",
      driver: "mock",
      availability: "unknown",
      capabilities: { ...caps, rewind: "none", usage: "none", cost: "none" },
      config: [],
      models: [],
    };
    const { server } = sessionServer({ agents: [unchecked] });
    window.location.hash = "#/settings/agents";
    renderApp({ connectorFor: server.connectorFor, saved: [A] });
    const card = await screen.findByRole("listitem", { name: "Fresh" });
    expect(card.querySelector('[data-capabilities="unknown"]')?.textContent).toBe(
      "Not known until the agent has been checked.",
    );
    expect(card.textContent).not.toContain("Cannot rewind");
    expect(card.textContent).not.toContain("Reports no cost");
  });
});

describe("the revert dialog", () => {
  it("cannot be closed while the revert runs, so its result is shown", async () => {
    let answer: (() => void) | null = null;
    const { server } = sessionServer({
      turns: [makeTurn(0)],
      handle: (req) => {
        if (req.method === "workspace/diff") return { files: [] };
        if (req.method === "workspace/revert") {
          answer = () =>
            server.send({
              jsonrpc: "2.0",
              id: req.id,
              result: { conversation_rewound: true, files: [], rewound_turn_ids: ["trn_0001"] },
            });
          return undefined;
        }
        return {};
      },
    });
    window.location.hash = "#/s/ses_0001/changes";
    renderApp({ connectorFor: server.connectorFor, saved: [A] });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Revert to before turn 1" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert to before turn 1" });
    await user.click(within(dialog).getByRole("button", { name: "Revert files and conversation" }));
    await waitFor(() => expect(answer).not.toBeNull());
    expect(
      (within(dialog).getByRole("button", { name: "Cancel" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Revert to before turn 1" })).toBeTruthy();

    act(() => (answer as unknown as () => void)());
    const done = await screen.findByRole("dialog", { name: "Reverted" });
    expect(done.textContent).toContain(
      "Turn 1 undone. It stays in the history, and its usage stays counted.",
    );
  });
});
