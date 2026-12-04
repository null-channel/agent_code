// The usage pages: the session's six numbers (from the recorded `usage` scenario), totals by
// day, agent, model and project against a scripted server with missing members and every
// cost label, the drill-down to turns, and the export.

import { formatUsage } from "@agentcode/client";
import type { UsageGroup, UsageRow, UsageSummaryResult } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { loadTranscript, loadViews } from "../../../test/fixtures";
import { renderApp, savedServer } from "../../../test/render";
import { ScenarioServer } from "../../../test/scenario-server";
import { csvCell, groupsToCsv, turnRowsToCsv } from "../usage/export";
import { boundsOf, drillDownOf } from "../usage/period";
import { sessionServer } from "./helpers";

const COST = { amount: 0.0421, currency: "USD" };

const GROUPS: UsageGroup[] = [
  {
    key: "mock",
    label: "Mock Agent",
    turns: 3,
    usage: {
      tokens: { input: 18234, output: 2210, cache_read: 150112 },
      cost: { ...COST, source: "reported" },
      billing: "metered",
      duration_ms: { total: 81234, working: 61234, waiting: 20000 },
      tool_calls: 14,
      changes: { files: 3, added: 41, removed: 12 },
      context: { used: 48211, size: 1000000 },
    },
  },
  { key: "est", turns: 1, usage: { cost: { ...COST, source: "estimated" }, billing: "metered" } },
  {
    key: "sub",
    turns: 2,
    usage: { cost: { ...COST, source: "estimated" }, billing: "subscription" },
  },
  // Reports nothing at all: every number is a dash.
  { key: "bare", turns: 1, usage: {} },
];

const TOTAL: UsageGroup = {
  key: "",
  turns: 7,
  usage: { cost: { amount: 0.1263, currency: "USD", source: "estimated" }, billing: "mixed" },
};

const SUMMARY: UsageSummaryResult = { groups: GROUPS, total: TOTAL };

const ROWS: UsageRow[] = [
  {
    turn_id: "trn_0003",
    session_id: "ses_0001",
    project_id: "prj_0001",
    agent_id: "mock",
    driver: "mock",
    model: "mock-small",
    purpose: "turn",
    started_at: "2026-01-01T00:03:00.000Z",
    usage: { cost: { ...COST, source: "reported" }, tool_calls: 2 },
  },
  {
    session_id: "ses_0001",
    project_id: "prj_0001",
    agent_id: "mock",
    driver: "mock",
    purpose: "title",
    started_at: "2026-01-01T00:02:00.000Z",
    usage: {},
  },
];

function cell(row: HTMLElement, name: string): string {
  return row.querySelector(`[data-usage="${name}"]`)?.textContent ?? "";
}

function openUsage() {
  const { server } = sessionServer({
    handle: (req) => {
      if (req.method === "usage/summary") return SUMMARY;
      if (req.method === "usage/turns") {
        return req.params.cursor === undefined
          ? { items: [ROWS[0]], next_cursor: "c1" }
          : { items: [ROWS[1]] };
      }
      return {};
    },
  });
  window.location.hash = "#/usage";
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return server;
}

describe("the usage page", () => {
  it("shows totals with every cost label, dashes for what is not reported, and the notes", async () => {
    const server = openUsage();
    const user = userEvent.setup();
    const table = await screen.findByRole("table", { name: "Usage by day" });
    const first = server.requests("usage/summary")[0]?.params;
    expect(first?.group_by).toBe("day");
    expect(typeof first?.since).toBe("string");

    await user.click(await screen.findByRole("button", { name: "Agent" }));
    const byAgent = await screen.findByRole("table", { name: "Usage by agent" });
    expect(server.requests("usage/summary").at(-1)?.params).toEqual(
      expect.objectContaining({ group_by: "agent" }),
    );
    expect(table.isConnected).toBe(false);
    const row = (key: string) => byAgent.querySelector(`[data-group="${key}"]`) as HTMLElement;

    // The six numbers, formatted as every client formats them.
    const full = formatUsage(GROUPS[0]?.usage ?? {}, 3);
    expect(cell(row("mock"), "tokens")).toBe(full.tokens);
    expect(cell(row("mock"), "time")).toBe(full.time);
    expect(cell(row("mock"), "turns")).toBe(full.turns);
    expect(cell(row("mock"), "changes")).toBe(full.changes);
    expect(cell(row("mock"), "context")).toBe(full.context);
    // Every cost label.
    expect(cell(row("mock"), "cost")).toBe("$0.0421 reported");
    expect(cell(row("est"), "cost")).toBe("about $0.0421 estimated");
    expect(cell(row("sub"), "cost")).toBe("about $0.0421 at API prices (included in subscription)");
    expect(cell(row("bare"), "cost")).toBe("— not available");
    expect(cell(row("total"), "cost")).toBe("about $0.1263 mixed billing");
    // A number an agent does not report is a dash, never zero.
    for (const name of ["tokens", "time", "changes", "context"]) {
      expect(cell(row("bare"), name)).toBe("—");
    }
    expect(cell(row("bare"), "turns")).toBe("1 turn, — tool calls");
    expect(row("est").textContent).toContain("est");
    expect(row("mock").textContent).toContain("Mock Agent");
    expect(screen.getByText("Context is the latest value, not a sum.")).toBeTruthy();
    expect(screen.getByText("Billing differs between the turns in this total.")).toBeTruthy();
  });

  it("opens the turns behind a row, pages them, and changes the period", async () => {
    const server = openUsage();
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Agent" }));
    await screen.findByRole("table", { name: "Usage by agent" });
    await user.click(screen.getByRole("button", { name: "Mock Agent: show the turns" }));

    const panel = await screen.findByRole("region", { name: "Turns behind Mock Agent" });
    await within(panel).findByText("mock-small");
    const params = server.requests("usage/turns")[0]?.params;
    expect(params?.filter).toEqual({ agent_id: "mock" });
    expect(params?.since).toBe(server.requests("usage/summary").at(-1)?.params.since);
    const turnRow = panel.querySelector('[data-turn="trn_0003"]') as HTMLElement;
    expect(cell(turnRow, "cost")).toBe("$0.0421 reported");
    expect(cell(turnRow, "tokens")).toBe("—");

    await user.click(within(panel).getByRole("button", { name: "Load older turns" }));
    await within(panel).findByText("Session title");
    expect(server.requests("usage/turns")[1]?.params.cursor).toBe("c1");
    expect(within(panel).queryByRole("button", { name: "Load older turns" })).toBeNull();
    expect(within(panel).getAllByText("Review")).toHaveLength(2);

    await user.selectOptions(screen.getByLabelText("Period"), "all");
    await waitFor(() =>
      expect(server.requests("usage/summary").at(-1)?.params).toEqual({ group_by: "agent" }),
    );
    expect(screen.queryByRole("region", { name: "Turns behind Mock Agent" })).toBeNull();
  });

  it("exports the rows as CSV and JSON, built in the browser", async () => {
    openUsage();
    const user = userEvent.setup();
    const blobs: Blob[] = [];
    const names: string[] = [];
    Object.assign(URL, {
      createObjectURL: (b: Blob) => {
        blobs.push(b);
        return "blob:test";
      },
      revokeObjectURL: () => {},
    });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });
    await screen.findByRole("table", { name: "Usage by day" });
    await user.click(screen.getByRole("button", { name: "Export as CSV" }));
    await user.click(screen.getByRole("button", { name: "Export as JSON" }));
    expect(names[0]).toMatch(/^usage-by-day-\d{4}-\d{2}-\d{2}\.csv$/);
    expect(names[1]).toMatch(/\.json$/);
    const csv = await (blobs[0] as Blob).text();
    expect(csv).toBe(groupsToCsv("day", GROUPS, TOTAL));
    const json = JSON.parse(await (blobs[1] as Blob).text()) as UsageSummaryResult;
    expect(json.groups).toEqual(GROUPS);
    expect(json.total).toEqual(TOTAL);
  });

  it("says so while not connected", async () => {
    window.location.hash = "#/usage";
    renderApp({ connectorFor: () => () => Promise.reject(new Error("down")), saved: [] });
    const heading = await screen.findByRole("heading", { level: 1, name: "Usage" });
    expect(heading.parentElement?.textContent).toContain("Not connected.");
    expect(screen.queryByRole("table")).toBeNull();
  });
});

describe("CSV", () => {
  it("leaves missing numbers empty, never zero, and quotes and neutralises text", () => {
    const csv = groupsToCsv("agent", GROUPS, TOTAL).split("\r\n");
    expect(csv[0]).toBe(
      "group_by,key,label,turns,tokens_input,tokens_output,tokens_cache_read,tokens_cache_write,tokens_reasoning,cost_amount,cost_currency,cost_source,billing,duration_total_ms,duration_working_ms,duration_waiting_ms,tool_calls,files_changed,lines_added,lines_removed,context_used,context_size",
    );
    expect(csv[1]).toBe(
      "agent,mock,Mock Agent,3,18234,2210,150112,,,0.0421,USD,reported,metered,81234,61234,20000,14,3,41,12,48211,1000000",
    );
    expect(csv[4]).toBe("agent,bare,,1,,,,,,,,,,,,,,,,,,");
    expect(csv[5]?.startsWith("total,,,7,")).toBe(true);
    expect(csvCell('say "hi", then\nleave')).toBe('"say ""hi"", then\nleave"');
    expect(csvCell("=HYPERLINK(1)")).toBe("'=HYPERLINK(1)");
    expect(csvCell("-1+2")).toBe("'-1+2");
    expect(csvCell(-1)).toBe("-1");
    const turns = turnRowsToCsv(ROWS).split("\r\n");
    expect(turns[1]?.startsWith("trn_0003,ses_0001,prj_0001,mock,mock,mock-small,turn,")).toBe(
      true,
    );
    expect(turns[2]?.startsWith(",ses_0001,prj_0001,mock,mock,,title,")).toBe(true);
  });
});

describe("periods", () => {
  it("bounds presets and custom dates, and drills into a day within the period", () => {
    const now = Date.parse("2026-12-03T12:34:56.000Z");
    expect(boundsOf("all", "", "", now)).toEqual({});
    expect(boundsOf("7d", "", "", now)).toEqual({ since: "2026-11-26T12:34:00.000Z" });
    const custom = boundsOf("custom", "2026-11-01", "2026-11-30", now);
    expect(Date.parse(custom.until ?? "") - Date.parse(custom.since ?? "")).toBeGreaterThan(
      29 * 86_400_000,
    );
    expect(boundsOf("custom", "", "nonsense", now)).toEqual({});
    const day = drillDownOf("day", "2026-11-30", { since: "2026-11-30T12:00:00.000Z" });
    expect(day?.since).toBe("2026-11-30T12:00:00.000Z");
    expect(day?.filter).toBeUndefined();
    expect(drillDownOf("model", "m", {})).toEqual({ filter: { model: "m" } });
    expect(drillDownOf("project", "prj_1", {})).toEqual({ filter: { project_id: "prj_1" } });
    expect(drillDownOf("weekday", "x", {})).toBeNull();
  });
});

describe("the session's Usage tab", () => {
  it("shows the six numbers of the recorded usage scenario and the turn behind them", async () => {
    const scenario = new ScenarioServer(loadTranscript("usage"));
    window.location.hash = `#/s/${scenario.session.id}`;
    renderApp({ connectorFor: scenario.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    await screen.findByRole("heading", { level: 1 });
    const t = loadTranscript("usage").records.find(
      (r) => r.type === "message" && r.dir === "to_server" && r.message.method === "turn/start",
    );
    const prompt =
      t?.type === "message"
        ? (t.message.params as { input: { text: string }[] }).input[0]?.text
        : "";
    await user.click(await screen.findByLabelText("Prompt"));
    await user.paste(prompt ?? "");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(scenario.done).toBe(true));
    expect(scenario.errors).toEqual([]);

    await user.click(screen.getByRole("tab", { name: "Usage" }));
    const session = await screen.findByRole("region", { name: "Session usage" });
    const final = loadViews("usage")[0]?.final as unknown as {
      usage: object;
      turns: { turn: { usage: object } }[];
    };
    const expected = formatUsage(final.usage, 1);
    await waitFor(() => expect(cell(session, "tokens")).toBe(expected.tokens));
    for (const key of ["time", "turns", "changes", "context"] as const) {
      expect(cell(session, key)).toBe(expected[key]);
    }
    expect(cell(session, "cost")).toContain("reported");

    const byTurn = screen.getByRole("region", { name: "Usage by turn" });
    const turnRow = byTurn.querySelector("[data-turn]") as HTMLElement;
    const perTurn = formatUsage(final.turns[0]?.turn.usage ?? {}, null);
    expect(cell(turnRow, "tokens")).toBe(perTurn.tokens);
    expect(within(byTurn).getByText("Turn 1")).toBeTruthy();
  });
});
