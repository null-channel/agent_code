import type { DriverOpenParams } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { baseCapabilities } from "./capabilities.js";
import { invalidParams } from "./errors.js";
import { createEchoDriver } from "./example/echo.js";
import { DriverHarness, RpcError } from "./harness.js";
import type { Driver } from "./types.js";

const open = (session_id: string, extra: Partial<DriverOpenParams> = {}): DriverOpenParams => ({
  agent_id: "echo",
  cwd: "/tmp",
  session_id,
  ...extra,
});

async function rpcError(promise: Promise<unknown>): Promise<RpcError> {
  try {
    await promise;
  } catch (err) {
    if (err instanceof RpcError) return err;
    throw err;
  }
  throw new Error("expected an error answer");
}

describe("serveDriver with the echo driver", () => {
  it("initializes with the lower protocol version", async () => {
    const h = await DriverHarness.start(createEchoDriver(), { initialize: false });
    const r = await h.call("driver/initialize", { protocol: 7, host: { name: "t", version: "1" } });
    expect(r).toEqual({ protocol: 1, driver: { kind: "echo", name: "Echo", version: "0.1.0" } });
    await h.shutdown();
  });

  it("refuses calls before initialize", async () => {
    const h = await DriverHarness.start(createEchoDriver(), { initialize: false });
    const err = await rpcError(h.call("driver/probe", { agent_id: "echo" }));
    expect(err.error.code).toBe(-32007);
    expect(err.error.data?.driver?.code).toBe("invalid_state");
    await h.shutdown();
  });

  it("runs a turn and sends ready before the open answer", async () => {
    const h = await DriverHarness.start(createEchoDriver());
    const result = await h.call("session/open", open("s1"));
    expect(result.resume_token).toBe("echo:s1");
    expect(h.eventsFor("s1")[0]).toEqual({ type: "ready", config: {}, resume_token: "echo:s1" });
    await h.call("turn/start", {
      session_id: "s1",
      input: [{ type: "text", text: "hello there" }],
    });
    expect(h.eventsFor("s1").map((e) => e.type)).toContain("turn_started");
    const done = await h.waitFor("s1", "turn_completed");
    expect(done.stop_reason).toBe("end_turn");
    const completed = h.eventsFor("s1").find((e) => e.type === "item_completed");
    expect(completed).toMatchObject({ item: { kind: "agent_message", text: "hello there" } });
    expect(h.violations("s1")).toEqual([]);
    await h.shutdown();
  });

  it("interrupts a running turn", async () => {
    const h = await DriverHarness.start(createEchoDriver(50));
    await h.call("session/open", open("s1"));
    await h.call("turn/start", {
      session_id: "s1",
      input: [{ type: "text", text: "a b c d e f" }],
    });
    await h.call("turn/interrupt", { session_id: "s1" });
    const done = await h.waitFor("s1", "turn_completed");
    expect(done.stop_reason).toBe("interrupted");
    expect(h.violations("s1")).toEqual([]);
    await h.shutdown();
  });

  it("answers typed errors for unknown sessions, unsupported methods and bad params", async () => {
    const h = await DriverHarness.start(createEchoDriver());
    await h.call("session/open", open("s1"));
    const notFound = await rpcError(h.call("turn/interrupt", { session_id: "nope" }));
    expect(notFound.error.code).toBe(-32003);
    const steer = await rpcError(h.call("turn/steer", { session_id: "s1", input: [] }));
    expect(steer.error.code).toBe(-32005);
    expect(steer.error.data).toMatchObject({
      capability: "steer",
      driver: { code: "unsupported" },
    });
    const dup = await rpcError(h.call("session/open", open("s1")));
    expect(dup.error.code).toBe(-32602);
    const bad = await rpcError(h.call("turn/start", { session_id: "s1" } as never));
    expect(bad.error.code).toBe(-32602);
    await h.shutdown();
  });

  it("answers parse errors and unknown methods", async () => {
    const h = await DriverHarness.start(createEchoDriver());
    h.sendRaw("{not json");
    h.sendRaw(JSON.stringify({ jsonrpc: "2.0", id: 99, method: "nope/nope" }));
    await new Promise((r) => setTimeout(r, 20));
    const answers = h.stray.map((l) => JSON.parse(l));
    expect(answers).toContainEqual(
      expect.objectContaining({ id: null, error: expect.objectContaining({ code: -32700 }) }),
    );
    expect(answers).toContainEqual(
      expect.objectContaining({ id: 99, error: expect.objectContaining({ code: -32601 }) }),
    );
    await h.shutdown();
  });

  it("closes sessions idempotently and on shutdown", async () => {
    let closed = 0;
    const echo = createEchoDriver();
    const driver: Driver = {
      ...echo,
      open: async (params, events) => {
        const opened = await echo.open(params, events);
        const inner = opened.session;
        return {
          result: opened.result,
          session: {
            ...bind(inner),
            close: async () => {
              closed++;
            },
          },
        };
      },
    };
    const h = await DriverHarness.start(driver);
    await h.call("session/open", open("a"));
    await h.call("session/open", open("b"));
    await h.call("session/close", { session_id: "a" });
    await h.call("session/close", { session_id: "a" });
    await h.shutdown();
    expect(closed).toBe(2);
  });

  it("sends no events when open fails", async () => {
    const driver: Driver = {
      descriptor: { kind: "x", name: "X", version: "0" },
      probe: async () => ({ installed: false, models: [], config: [] }),
      open: async (_params, events) => {
        events.ready({});
        events.itemStarted({
          id: "n",
          status: "completed",
          kind: "notice",
          code: "other",
          level: "info",
          text: "x",
        });
        throw invalidParams("bad settings");
      },
    };
    const h = await DriverHarness.start(driver);
    const err = await rpcError(h.call("session/open", open("s")));
    expect(err.error.data?.driver).toEqual({ code: "invalid_params", message: "bad settings" });
    expect(h.eventsFor("s")).toEqual([]);
    await h.shutdown();
  });

  it("closes open sessions when the host goes away", async () => {
    let closed = false;
    const driver: Driver = {
      descriptor: { kind: "x", name: "X", version: "0" },
      probe: async () => ({ installed: true, models: [], config: [] }),
      open: async () => ({
        result: { capabilities: baseCapabilities(), config: {} },
        session: {
          startTurn: async () => {},
          interrupt: async () => {},
          resolveRequest: async () => {},
          setConfig: async () => "immediate",
          close: async () => {
            closed = true;
          },
        },
      }),
    };
    const h = await DriverHarness.start(driver);
    await h.call("session/open", open("s"));
    await h.disconnect();
    expect(closed).toBe(true);
  });

  it("answers calls still in flight before answering shutdown", async () => {
    const driver: Driver = {
      ...createEchoDriver(),
      probe: async () => {
        await new Promise((r) => setTimeout(r, 30));
        return { installed: true, models: [], config: [] };
      },
    };
    const h = await DriverHarness.start(driver);
    const probe = h.call("driver/probe", { agent_id: "echo" });
    await h.shutdown();
    expect(await probe).toMatchObject({ installed: true });
  });

  it("answers shutdown even when the input ends right after it", async () => {
    const h = await DriverHarness.start(createEchoDriver());
    await h.call("session/open", open("s1"));
    const answer = h.call("driver/shutdown", {});
    await h.disconnect();
    expect(await answer).toEqual({});
  });
});

function bind<T extends object>(obj: T): T {
  const out: Record<string, unknown> = {};
  const proto = Object.getPrototypeOf(obj) as Record<string, unknown>;
  for (const key of Object.getOwnPropertyNames(proto)) {
    const value = (obj as Record<string, unknown>)[key];
    if (typeof value === "function" && key !== "constructor") out[key] = value.bind(obj);
  }
  return out as T;
}
