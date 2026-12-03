// Shutdown and end of input: sessions still opening are closed once they open, and the driver's
// own shutdown runs either way.

import type { DriverOpenParams } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { baseCapabilities } from "./capabilities.js";
import { DriverHarness } from "./harness.js";
import type { Driver } from "./types.js";

const open = (session_id: string): DriverOpenParams => ({ agent_id: "x", cwd: "/tmp", session_id });

function slowDriver(openMs: number, log: string[]): Driver {
  return {
    descriptor: { kind: "x", name: "X", version: "0" },
    probe: async () => ({ installed: true, models: [], config: [] }),
    open: async (params) => {
      await new Promise((r) => setTimeout(r, openMs));
      log.push(`opened ${params.session_id}`);
      return {
        result: { capabilities: baseCapabilities(), config: {} },
        session: {
          startTurn: async () => {},
          interrupt: async () => {},
          resolveRequest: async () => {},
          setConfig: async () => "immediate",
          close: async () => {
            log.push(`closed ${params.session_id}`);
          },
        },
      };
    },
    shutdown: async () => {
      log.push("driver shutdown");
    },
  };
}

describe("closing while a session is opening", () => {
  it("closes a session whose open completes after shutdown started", async () => {
    const log: string[] = [];
    const h = await DriverHarness.start(slowDriver(30, log), { settleMs: 1 });
    const opening = h.call("session/open", open("late")).catch((e: unknown) => e);
    await new Promise((r) => setTimeout(r, 5));
    await h.shutdown();
    expect(log).toEqual(["opened late", "closed late", "driver shutdown"]);
    expect(await opening).toMatchObject({ error: { data: { driver: { code: "invalid_state" } } } });
  });

  it("closes it too when the input ends instead", async () => {
    const log: string[] = [];
    const h = await DriverHarness.start(slowDriver(30, log), { settleMs: 1 });
    void h.call("session/open", open("late")).catch(() => undefined);
    await new Promise((r) => setTimeout(r, 5));
    await h.disconnect();
    expect(log).toEqual(["opened late", "closed late", "driver shutdown"]);
  });

  it("runs the driver's shutdown at end of input with no session", async () => {
    const log: string[] = [];
    const h = await DriverHarness.start(slowDriver(0, log));
    await h.disconnect();
    expect(log).toEqual(["driver shutdown"]);
  });
});
