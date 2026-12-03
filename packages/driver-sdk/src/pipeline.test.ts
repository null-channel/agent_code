// A host may send calls without waiting for the `driver/initialize` answer: they must not race it.

import { describe, expect, it } from "vitest";
import { createEchoDriver } from "./example/echo.js";
import { DriverHarness } from "./harness.js";
import type { Driver } from "./types.js";

describe("pipelined calls after driver/initialize", () => {
  it("waits for a slow initialize before serving the next call", async () => {
    const echo = createEchoDriver();
    const driver: Driver = {
      ...echo,
      initialize: () => new Promise<void>((resolve) => setTimeout(resolve, 20)),
    };
    const h = await DriverHarness.start(driver, { initialize: false });
    const init = h.call("driver/initialize", { protocol: 1, host: { name: "t", version: "1" } });
    const probe = h.call("driver/probe", { agent_id: "echo" });
    await init;
    expect(await probe).toMatchObject({ installed: true });
    await h.shutdown();
  });
});
