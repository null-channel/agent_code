import { waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FakeServer, INIT_RESULT, rpcError } from "../test/fake-server";
import { MobileConnection } from "./connection";
import { type Login, portStore } from "./login";

const login = {
  address: "wss://box:7433/ws",
  serverId: INIT_RESULT.server.id,
  token: "act_secret",
};
let connection: MobileConnection;
afterEach(() => connection?.close());

function setup(initial: Login | null = null) {
  let saved = initial;
  const store = {
    read: async () => saved,
    write: vi.fn(async (value: Login | null) => {
      saved = value;
    }),
  };
  const server = new FakeServer();
  server.handshake = ({ method }) =>
    method === "auth/pair/redeem" ? { secret: login.token } : INIT_RESULT;
  server.handler = () => ({ items: [], agents: [], projects: [] });
  connection = new MobileConnection(server.connectorFor, store);
  return { server, store };
}

it("persists only the redeemed token, restores on cold start and forgets on disconnect", async () => {
  const { server, store } = setup();
  connection.connect("box:7433", "ABCD-2345", "pair", true);
  await waitFor(() => expect(store.write).toHaveBeenCalledWith(login));
  connection.close();
  expect(await store.read()).toEqual(login);
  connection = new MobileConnection(server.connectorFor, store);
  await connection.restore();
  await waitFor(() => expect(connection.getSnapshot().active?.online).toBe(true));
  expect(server.requests("auth/pair/redeem")).toHaveLength(1);
  expect(server.requests("initialize").at(-1)?.params.token).toBe(login.token);
  expect(server.urls).toEqual([login.address, login.address]);
  connection.disconnect();
  expect(await store.read()).toBeNull();
});

it("never stores a token when opted out", async () => {
  const { store } = setup();
  connection.connect(login.address, login.token, "token", false);
  await waitFor(() => expect(connection.getSnapshot().active?.online).toBe(true));
  expect(await store.read()).toBeNull();
});

it("keeps the login when offline and retries without a new code", async () => {
  const { server, store } = setup(login);
  server.refuse = new Error("offline");
  await connection.restore();
  await waitFor(() => expect(connection.getSnapshot().error).toMatch(/still saved/));
  expect(await store.read()).toEqual(login);
  server.refuse = undefined;
  await connection.restore();
  await waitFor(() => expect(connection.getSnapshot().active?.online).toBe(true));
});

it.each(["revoked", "different server"])("forgets a saved login on %s", async (reason) => {
  const { server, store } = setup(login);
  server.handshake = () => {
    if (reason === "revoked") throw rpcError(-32000, "revoked");
    return { ...INIT_RESULT, server: { ...INIT_RESULT.server, id: "other" } };
  };
  await connection.restore();
  await waitFor(() => expect(store.write).toHaveBeenCalledWith(null));
  expect(connection.getSnapshot().active).toBeNull();
  expect(server.requests("server/subscribe")).toHaveLength(0);
});

it("only restores complete canonical secure login records from the device port", async () => {
  const channel = new MessageChannel();
  const storage = portStore(channel.port1);
  channel.port2.onmessage = () =>
    channel.port2.postMessage(JSON.stringify({ ...login, address: "ws://box/ws" }));
  try {
    await expect(storage.read()).rejects.toThrow("Invalid saved login");
  } finally {
    channel.port1.close();
    channel.port2.close();
  }
});
