import type { ClientParams, ClientResult } from "@agentcode/protocol";
import { MAX_MESSAGE_BYTES } from "@agentcode/protocol";
import { afterEach, describe, expect, expectTypeOf, it, vi } from "vitest";
import { AgentClient } from "./client.js";
import { ClientError, isClientError, isRpcError, RpcError } from "./errors.js";
import { CLIENT_INFO, FakeServer, INIT_RESULT, waitFor } from "./test/fake-server.js";

function setup(options: Partial<ConstructorParameters<typeof AgentClient>[0]> = {}) {
  const server = new FakeServer();
  const client = new AgentClient({
    connect: server.connector,
    client: CLIENT_INFO,
    backoff: { initialMs: 1, jitter: false },
    ...options,
  });
  return { server, client };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("typed calls", () => {
  it("sends params and returns the typed result, correlated by id", async () => {
    const { server, client } = setup();
    server.handler = (req) => {
      if (req.method === "session/get") return { session: { id: req.params.session_id } };
      if (req.method === "ping") return {};
      return undefined;
    };
    client.start();
    const [a, b] = await Promise.all([
      client.call("session/get", { session_id: "ses_1" }),
      client.call("ping"),
    ]);
    expectTypeOf(a).toEqualTypeOf<ClientResult<"session/get">>();
    expect(a.session.id).toBe("ses_1");
    expect(b).toEqual({});
    const ids = server.received.map((r) => r.id);
    expect(new Set(ids).size).toBe(ids.length);
    client.close();
  });

  it("answers out of order", async () => {
    const { server, client } = setup();
    const held: number[] = [];
    server.handler = (req) => {
      held.push(req.id);
      return undefined;
    };
    client.start();
    const first = client.call("session/get", { session_id: "ses_1" });
    const second = client.call("session/get", { session_id: "ses_2" });
    await waitFor(() => held.length === 2);
    server.reply(held[1] as number, { session: { id: "ses_2" } });
    server.reply(held[0] as number, { session: { id: "ses_1" } });
    expect((await first).session.id).toBe("ses_1");
    expect((await second).session.id).toBe("ses_2");
    client.close();
  });

  it("types params: required ones must be given, empty ones may be left out", () => {
    expectTypeOf<ClientParams<"turn/start">>().toHaveProperty("session_id");
    const client = new AgentClient({ connect: new FakeServer().connector, client: CLIENT_INFO });
    // @ts-expect-error turn/start needs params.
    void client.call("turn/start").catch(() => {});
    void client.call("agent/list").catch(() => {});
    void client.call("session/list", {}).catch(() => {});
    client.close();
  });

  it("gives every mutating call an idempotency key, and none to the others", async () => {
    const { server, client } = setup();
    server.handler = () => ({});
    client.start();
    await client.call("turn/start", { session_id: "ses_1", input: [] });
    await client.call("turn/interrupt", { session_id: "ses_1" }, { idempotencyKey: "mine" });
    await client.call("session/get", { session_id: "ses_1" }).catch(() => {});
    const [start, interrupt, get] = [
      server.requests("turn/start")[0],
      server.requests("turn/interrupt")[0],
      server.requests("session/get")[0],
    ];
    expect(start?.params.idempotency_key).toMatch(/^idk_[0-9a-f]{32}$/);
    expect(interrupt?.params.idempotency_key).toBe("mine");
    expect(get?.params).not.toHaveProperty("idempotency_key");
    client.close();
  });

  it("types protocol errors with their code and data", async () => {
    const { server, client } = setup();
    server.handler = (req) => {
      if (req.method === "session/get") {
        throw { code: -32003, message: "`ses_missing` not found", data: { id: "ses_missing" } };
      }
      throw { code: -32005, message: "no fork", data: { capability: "fork" } };
    };
    client.start();
    const e = await client.call("session/get", { session_id: "ses_missing" }).catch((x) => x);
    expect(e).toBeInstanceOf(RpcError);
    expect(isRpcError(e, "not_found")).toBe(true);
    expect(isRpcError(e, -32003)).toBe(true);
    expect(isRpcError(e, "conflict")).toBe(false);
    expect((e as RpcError).data?.id).toBe("ses_missing");
    expect((e as RpcError).method).toBe("session/get");
    const f = await client.call("session/fork", { session_id: "ses_1" }).catch((x) => x);
    expect((f as RpcError).codeName).toBe("unsupported");
    expect((f as RpcError).data?.capability).toBe("fork");
    client.close();
  });

  it("times calls out", async () => {
    vi.useFakeTimers();
    const { server, client } = setup({ callTimeoutMs: 1000 });
    server.handler = () => undefined;
    client.start();
    const p = client.call("ping").catch((x) => x);
    const q = client.call("ping", {}, { timeoutMs: 5000 }).catch((x) => x);
    await vi.advanceTimersByTimeAsync(1001);
    expect(isClientError(await p, "timeout")).toBe(true);
    await vi.advanceTimersByTimeAsync(4000);
    expect(isClientError(await q, "timeout")).toBe(true);
    client.close();
  });

  it("cancels calls, and ignores a late answer", async () => {
    const { server, client } = setup();
    const ids: number[] = [];
    server.handler = (req) => {
      ids.push(req.id);
      return undefined;
    };
    client.start();
    const ctl = new AbortController();
    const p = client.call("ping", {}, { signal: ctl.signal }).catch((x) => x);
    await waitFor(() => ids.length === 1);
    ctl.abort();
    const e = await p;
    expect(e).toBeInstanceOf(ClientError);
    expect((e as ClientError).kind).toBe("cancelled");
    server.reply(ids[0] as number, {});
    const already = new AbortController();
    already.abort();
    expect(
      isClientError(
        await client.call("ping", {}, { signal: already.signal }).catch((x) => x),
        "cancelled",
      ),
    ).toBe(true);
    client.close();
  });

  it("refuses a message over the size limit", async () => {
    const { client } = setup();
    const huge = "x".repeat(MAX_MESSAGE_BYTES);
    const e = await client
      .call("turn/start", { session_id: "ses_1", input: [{ type: "text", text: huge }] })
      .catch((x) => x);
    expect(isClientError(e, "too_large")).toBe(true);
    client.close();
  });

  it("waits for the connection, and rejects everything on close", async () => {
    const { server, client } = setup();
    server.handler = () => undefined;
    const early = client.call("ping");
    client.start();
    await waitFor(() => server.requests("ping").length === 1);
    client.close();
    expect(isClientError(await early.catch((x) => x), "closed")).toBe(true);
    expect(isClientError(await client.call("ping").catch((x) => x), "closed")).toBe(true);
    expect(client.status.getSnapshot()).toEqual({ state: "closed" });
  });

  it("answers server requests with method_not_found and passes notifications on", async () => {
    const { server, client } = setup();
    const seen: string[] = [];
    client.onNotification((method) => seen.push(method));
    client.start();
    await waitFor(() => client.status.getSnapshot().state === "connected");
    const answers: string[] = [];
    server.current?.onMessage((t) => answers.push(t));
    server.send({ jsonrpc: "2.0", id: 99, method: "editor/context", params: {} });
    server.send({ jsonrpc: "2.0", method: "bridge/status", params: { state: "connected" } });
    await waitFor(() => answers.length === 1 && seen.length === 1);
    expect(JSON.parse(answers[0] as string)).toMatchObject({ id: 99, error: { code: -32601 } });
    expect(seen).toEqual(["bridge/status"]);
    client.close();
  });
});

describe("handshake", () => {
  it("initializes with the client info and token, and reports the result", async () => {
    const { server, client } = setup({ token: "act_secret" });
    client.start();
    await waitFor(() => client.status.getSnapshot().state === "connected");
    expect(server.received[0]).toMatchObject({
      method: "initialize",
      params: { protocol: 1, client: CLIENT_INFO, token: "act_secret", capabilities: {} },
    });
    const status = client.status.getSnapshot();
    expect(status.state === "connected" && status.handshake.initialize).toEqual(INIT_RESULT);
    client.close();
  });

  it("redeems a pairing code before initialize and keeps the token for reconnects", async () => {
    const paired: string[] = [];
    const { server, client } = setup({
      pairingCode: "ABCD-1234",
      onPaired: (r) => paired.push(r.secret),
    });
    server.handshake = (req) =>
      req.method === "auth/pair/redeem"
        ? {
            secret: "act_paired",
            token: { id: "tok_1", name: "x", scopes: ["read"], created_at: "t" },
          }
        : INIT_RESULT;
    client.start();
    await waitFor(() => client.status.getSnapshot().state === "connected");
    expect(server.received.map((r) => r.method)).toEqual(["auth/pair/redeem", "initialize"]);
    expect(server.received[0]?.params).toMatchObject({
      code: "ABCD-1234",
      client_name: CLIENT_INFO.name,
    });
    expect(server.received[0]?.params.idempotency_key).toEqual(expect.any(String));
    expect(server.received[1]?.params.token).toBe("act_paired");
    expect(paired).toEqual(["act_paired"]);
    expect(client.currentToken).toBe("act_paired");
    server.drop();
    await waitFor(() => server.received.length === 3);
    expect(server.received[2]).toMatchObject({
      method: "initialize",
      params: { token: "act_paired" },
    });
    client.close();
  });

  it("stops for good when the server refuses the token", async () => {
    const { server, client } = setup({ token: "act_bad" });
    server.handshake = () => {
      throw { code: -32001, message: "bad token" };
    };
    const pending = client.call("ping").catch((x) => x);
    client.start();
    await waitFor(() => client.status.getSnapshot().state === "disconnected");
    expect(client.status.getSnapshot()).toMatchObject({ retryInMs: null, reason: "bad token" });
    expect(isClientError(await pending, "closed")).toBe(true);
    expect(server.connections.length).toBe(1);
    client.close();
  });

  it("stops when the server answers with a protocol the client does not speak", async () => {
    const { server, client } = setup();
    server.handshake = () => ({ ...INIT_RESULT, protocol: 2 });
    client.start();
    await waitFor(() => client.status.getSnapshot().state === "disconnected");
    expect(client.status.getSnapshot()).toMatchObject({ retryInMs: null });
    client.close();
  });
});
