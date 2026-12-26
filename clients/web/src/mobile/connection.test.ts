import { waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { mobileEndpoint } from "../common/mobile-endpoint";
import { FakeServer, INIT_RESULT, rpcError } from "../test/fake-server";
import { MobileConnection } from "./connection";

describe("secure mobile endpoints", () => {
  it("defaults a host to WSS and the daemon route, preserving explicit proxy paths", () => {
    expect(mobileEndpoint(" devbox:7433 ")).toBe("wss://devbox:7433/ws");
    expect(mobileEndpoint("https://[::1]:7433/")).toBe("wss://[::1]:7433/ws");
    expect(mobileEndpoint("wss://example.test/server/ws")).toBe("wss://example.test/server/ws");
  });

  it.each([
    "",
    "ws://box",
    "http://box",
    "file:///foo",
    "wss://box:99999",
    "wss://me:pass@box",
    "box?token=secret",
    "box#secret",
    "wss://a\\b",
    "two hosts",
    "act_secret",
  ])("rejects %s", (input) => expect(mobileEndpoint(input)).toBeNull());
});

describe("mobile login", () => {
  let connection: MobileConnection;
  function setup() {
    const server = new FakeServer();
    server.handler = ({ method }) => {
      if (method === "project/list") return { projects: [] };
      if (method === "session/list") return { items: [] };
      if (method === "agent/list") return { agents: [] };
      return {};
    };
    connection = new MobileConnection(server.connectorFor);
    return server;
  }

  afterEach(() => connection.disconnect());

  it("redeems once, resumes the same client, and drops credentials on disconnect", async () => {
    const server = setup();
    server.handshake = ({ method }) =>
      method === "auth/pair/redeem" ? { secret: "act_private" } : INIT_RESULT;
    connection.connect("box", " ABCD-2345 ", "pair");
    await waitFor(() =>
      expect(connection.getSnapshot().active?.server.getSnapshot().sync).toBe("synced"),
    );
    const original = connection.getSnapshot().active;
    expect(server.requests("auth/pair/redeem")[0]?.params.code).toBe("ABCD-2345");
    server.drop();
    await waitFor(() => expect(connection.getSnapshot().active?.online).toBe(false));
    await waitFor(() => expect(server.requests("session/list")).toHaveLength(2));
    expect(connection.getSnapshot().active?.client).toBe(original?.client);
    expect(connection.getSnapshot().active?.online).toBe(true);
    expect(server.requests("auth/pair/redeem")).toHaveLength(1);
    expect(server.requests("initialize").map((req) => req.params.token)).toEqual([
      "act_private",
      "act_private",
    ]);
    expect(server.urls).toEqual(["wss://box/ws"]);
    expect(localStorage.length + sessionStorage.length).toBe(0);
    connection.disconnect();
    expect(connection.getSnapshot().active).toBeNull();
    await waitFor(() => expect(server.current?.state).toBe("closed"));
  });

  it.each([
    ["192.168.1.20", "443 (default)"],
    ["192.168.1.20:7433", "7433"],
  ])("reports the port when %s fails before sign-in", async (address, port) => {
    const server = setup();
    server.refuse = new Error("secret error detail");
    connection.connect(address, "ABCD-2345", "pair");
    await waitFor(() =>
      expect(connection.getSnapshot().error).toContain(`192.168.1.20 on port ${port}`),
    );
    expect(connection.getSnapshot().error).toContain("No pairing code was sent");
    expect(connection.getSnapshot().error).not.toMatch(/ABCD|secret/);
    expect(server.requests("auth/pair/redeem")).toHaveLength(0);
  });

  it("rejects operate-only credentials before subscribing", async () => {
    const server = setup();
    server.handshake = () => ({ ...INIT_RESULT, scopes: ["operate"] });
    connection.connect("box", "act_private", "token");
    await waitFor(() => expect(connection.getSnapshot().error).toMatch(/read scope/));
    expect(server.requests("server/subscribe")).toHaveLength(0);
  });

  it("does not reflect a server error containing the submitted secret", async () => {
    const server = setup();
    server.handshake = () => {
      throw rpcError(-32000, "bad act_private");
    };
    connection.connect("box", "act_private", "token");
    await waitFor(() => expect(connection.getSnapshot().error).toMatch(/refused/));
    expect(JSON.stringify(connection.getSnapshot())).not.toContain("act_private");
  });

  it("cancelling a pending login cannot close the next one", async () => {
    const server = setup();
    connection.connect("old.test", "act_old", "token");
    connection.disconnect();
    connection.connect("new.test", "act_new", "token");
    await waitFor(() => expect(connection.getSnapshot().active?.online).toBe(true));
    expect(server.requests("initialize").map((r) => r.params.token)).toEqual(["act_new"]);
    expect(server.connections[0]?.state).toBe("closed");
  });
});
