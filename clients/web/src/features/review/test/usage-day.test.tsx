// A day row opens the turns the server counted for that day, even when the server's time
// zone is not the browser's: the server here counts days in UTC+09:00 and computes its
// summaries and turn lists from the same rows, as the real one does.

import type { UsageRow } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Received } from "../../../test/fake-server";
import { renderApp, savedServer } from "../../../test/render";
import { drillDownOf } from "../usage/period";
import { serverDayBounds } from "../usage/server-day";
import { sessionServer } from "./helpers";

/** The server's zone: UTC+09:00, so its days start at 15:00 UTC the day before. */
const OFFSET = 9 * 3_600_000;

function serverDay(at: string): string {
  return new Date(Date.parse(at) + OFFSET).toISOString().slice(0, 10);
}

function row(turn: string, at: string): UsageRow {
  return {
    session_id: "ses_0001",
    project_id: "prj_0001",
    agent_id: "mock",
    driver: "mock",
    purpose: "turn",
    turn_id: turn as UsageRow["turn_id"],
    started_at: at,
    usage: { turns: 1 },
  } as UsageRow;
}

const ROWS: UsageRow[] = [
  row("trn_a", "2026-11-29T14:59:00.000Z"), // server: 2026-11-29
  row("trn_b", "2026-11-29T15:00:00.000Z"), // server: 2026-11-30 (its first minute)
  row("trn_c", "2026-11-30T03:00:00.000Z"), // server: 2026-11-30
  row("trn_d", "2026-11-30T14:59:59.000Z"), // server: 2026-11-30 (its last second)
  row("trn_e", "2026-11-30T15:00:00.000Z"), // server: 2026-12-01
  row("trn_f", "2026-11-30T23:00:00.000Z"), // server: 2026-12-01
];

function within_(params: Record<string, unknown>): UsageRow[] {
  const since = typeof params.since === "string" ? Date.parse(params.since) : -Infinity;
  const until = typeof params.until === "string" ? Date.parse(params.until) : Infinity;
  return ROWS.filter((r) => {
    const t = Date.parse(r.started_at);
    return t >= since && t < until;
  });
}

/** `usage/summary` and `usage/turns` as the server answers them, from ROWS. */
function answer(req: Received): unknown {
  const params = req.params as Record<string, unknown>;
  if (req.method === "usage/summary") {
    const days = new Map<string, number>();
    for (const r of within_(params)) {
      const d = serverDay(r.started_at);
      days.set(d, (days.get(d) ?? 0) + 1);
    }
    const groups = [...days].map(([key, turns]) => ({ key, turns, usage: { turns } }));
    const total = groups.reduce((n, g) => n + g.turns, 0);
    return { groups, total: { key: "", turns: total, usage: { turns: total } } };
  }
  if (req.method === "usage/turns") {
    return { items: within_(params).reverse() };
  }
  return undefined;
}

describe("a day's turns", () => {
  it("finds the bounds of the server's day from its summaries", async () => {
    const calls: Received[] = [];
    const call = ((method: string, params: unknown) => {
      const req = { method, params } as Received;
      calls.push(req);
      return Promise.resolve(answer(req));
    }) as unknown as Parameters<typeof serverDayBounds>[0];
    const day = await serverDayBounds(call, "2026-11-30");
    expect(within_({ ...day }).map((r) => r.turn_id)).toEqual(["trn_b", "trn_c", "trn_d"]);
    expect(calls.length).toBeLessThanOrEqual(16);
    expect(await serverDayBounds(call, "not a day")).toBeNull();
  });

  it("opens exactly the turns the server counted for the day, in any browser time zone", async () => {
    const { server } = sessionServer({ handle: answer });
    window.location.hash = "#/usage";
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    await user.selectOptions(await screen.findByLabelText("Period"), "all");
    const table = await screen.findByRole("table", { name: "Usage by day" });
    expect(screen.getByTestId("server-days").textContent).toContain("server's time zone");
    const dayRow = await waitFor(() => {
      const r = table.querySelector('[data-group="2026-11-30"]');
      if (r === null) throw new Error("no row yet");
      return r as HTMLElement;
    });
    await user.click(within(dayRow).getByRole("button", { name: /show the turns/ }));
    const panel = await screen.findByRole("region", { name: /^Turns behind/ });
    await waitFor(() =>
      expect(
        Array.from(panel.querySelectorAll("[data-turn]"), (r) => r.getAttribute("data-turn")),
      ).toEqual(["trn_d", "trn_c", "trn_b"]),
    );
  });

  it("keeps the period's bounds on a day's drill-down", () => {
    const d = drillDownOf("day", "2026-11-30", { since: "2026-11-30T12:00:00.000Z" });
    expect(d).toEqual({ since: "2026-11-30T12:00:00.000Z", serverDay: "2026-11-30" });
    expect(drillDownOf("day", "garbage", {})).toBeNull();
  });
});
