// The Vim keys of the usage page and the session's Usage tab (docs/keyboard.md 3.8): Enter on
// a row shows the turns behind its total, `-` closes them, `R` reloads; and `:usage` with its
// period, grouping and completion (3.10).

import type { TurnId, UsageRow } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { renderApp, savedServer } from "../../../test/render";
import { completeUsage, parseUsage } from "../commands";
import { usageRequests } from "../shared/requests";
import { makeTurn, sessionServer } from "./helpers";

afterEach(() => usageRequests.done());

const active = () => document.activeElement as HTMLElement;
const message = () => screen.getByTestId("key-message").textContent;

function row(turn: TurnId, purpose = "turn"): UsageRow {
  return {
    turn_id: turn,
    session_id: "ses_0001",
    project_id: "prj_0001",
    agent_id: "mock",
    driver: "mock",
    model: "mock-small",
    purpose,
    started_at: "2026-01-01T00:00:10.000Z",
    usage: {},
  };
}

function open(hash: string) {
  const { server, session } = sessionServer({
    turns: [makeTurn(0), makeTurn(1)],
    handle: (req) => {
      if (req.method === "usage/summary") {
        return {
          groups: [
            { key: "mock", label: "Mock Agent", turns: 2, usage: {} },
            { key: "other", label: "Other Agent", turns: 1, usage: {} },
          ],
          total: { key: "", turns: 3, usage: {} },
        };
      }
      if (req.method === "usage/turns") return { items: [row("trn_0001"), row("trn_0002")] };
      return {};
    },
  });
  window.location.hash = hash;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return { server, session };
}

describe("the usage page's keys", () => {
  it("Enter shows the turns behind a row, - closes them, R reloads", async () => {
    const { server } = open("#/usage");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Agent" }));
    await screen.findByRole("button", { name: "Mock Agent: show the turns" });
    await screen.findByTestId("bottom-line");
    await waitFor(() =>
      expect(server.requests("usage/summary").at(-1)?.params).toEqual(
        expect.objectContaining({ group_by: "agent" }),
      ),
    );
    // The rows are the table's rows.
    await user.keyboard("{Escape}j");
    expect(active().getAttribute("data-group")).toBe("mock");
    await user.keyboard("j");
    expect(active().getAttribute("data-group")).toBe("other");
    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Turns behind Other Agent" });
    expect(active()).toBe(panel);
    expect(server.requests("usage/turns").at(-1)?.params).toEqual(
      expect.objectContaining({ filter: { agent_id: "other" } }),
    );
    // The turns are rows of a pane of their own.
    await within(panel).findAllByText("mock-small");
    await user.keyboard("j");
    expect(panel.contains(active())).toBe(true);
    expect(active().getAttribute("data-turn")).toBe("trn_0001");
    await user.keyboard("-");
    expect(screen.queryByRole("region", { name: "Turns behind Other Agent" })).toBeNull();
    expect(active().getAttribute("data-group")).toBe("other");
    // - with nothing open goes on to the page.
    await user.keyboard("-");

    // The total's row: the turns behind the whole period.
    await user.keyboard("G");
    expect(active().getAttribute("data-group")).toBe("total");
    await user.keyboard("{Enter}");
    await screen.findByRole("region", { name: "Turns behind the total" });
    const last = server.requests("usage/turns").at(-1)?.params as Record<string, unknown>;
    expect(last.filter).toBeUndefined();
    expect(last.since).toBeDefined();

    const summaries = server.requests("usage/summary").length;
    const turns = server.requests("usage/turns").length;
    await user.keyboard("R");
    await waitFor(() => expect(server.requests("usage/summary").length).toBe(summaries + 1));
    await waitFor(() => expect(server.requests("usage/turns").length).toBe(turns + 1));
  });
});

describe("the session's Usage tab keys", () => {
  it("Enter on a turn shows its rows, on the session's numbers the session's", async () => {
    const { server } = open("#/s/ses_0001/usage");
    await screen.findByRole("region", { name: "Session usage" });
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard("j");
    expect(active().getAttribute("aria-label")).toBe("Session usage");
    await user.keyboard("jj");
    expect(active().getAttribute("data-turn")).toBe("trn_0002");
    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Rows for turn 2" });
    expect(active()).toBe(panel);
    // Only that turn's rows: `usage/turns` has no turn filter, so the rest are left out.
    await waitFor(() => expect(within(panel).getAllByText("mock-small")).toHaveLength(1));
    expect(panel.querySelector('[data-turn="trn_0002"]')).not.toBeNull();
    expect(server.requests("usage/turns").at(-1)?.params).toEqual(
      expect.objectContaining({ filter: { session_id: "ses_0001" } }),
    );
    const before = server.requests("usage/turns").length;
    await user.keyboard("R");
    await waitFor(() => expect(server.requests("usage/turns").length).toBe(before + 1));
    await user.keyboard("j-");
    expect(screen.queryByRole("region", { name: "Rows for turn 2" })).toBeNull();
    expect(active().getAttribute("data-turn")).toBe("trn_0002");

    await user.keyboard("gg{Enter}");
    await screen.findByRole("region", { name: "Rows for this session" });
    await user.keyboard("-");
    expect(active().getAttribute("aria-label")).toBe("Session usage");
  });
});

describe(":usage", () => {
  it("opens the usage page with the period and grouping asked for", async () => {
    const { server } = open("#/settings/about");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard(":usage 30d by model{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/usage"));
    await waitFor(() =>
      expect(server.requests("usage/summary").at(-1)?.params).toEqual(
        expect.objectContaining({ group_by: "model" }),
      ),
    );
    expect((screen.getByLabelText("Period") as HTMLSelectElement).value).toBe("30d");
    expect(screen.getByRole("button", { name: "Model" }).getAttribute("aria-pressed")).toBe("true");
    // Already on the page: it changes in place.
    await user.keyboard(":usage all by session{Enter}");
    await waitFor(() =>
      expect(server.requests("usage/summary").at(-1)?.params).toEqual({ group_by: "session" }),
    );
    expect(await screen.findByRole("table", { name: "Usage by session" })).toBeTruthy();
    await user.keyboard(":usage weekly{Enter}");
    expect(message()).toBe("Not a period or grouping: weekly");
  });

  it("completes its arguments, and replaces the engine's plain :usage in the help", async () => {
    open("#/settings/about");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard(":usage 3{Tab}");
    expect((screen.getByTestId("command-line") as HTMLInputElement).value).toBe("usage 30d ");
    await user.keyboard("{Tab}");
    expect((screen.getByTestId("command-line") as HTMLInputElement).value).toBe("usage 30d by ");
    await user.keyboard("m{Tab}");
    expect((screen.getByTestId("command-line") as HTMLInputElement).value).toBe(
      "usage 30d by model ",
    );
    expect(completeUsage([""])).toEqual(["1d", "7d", "30d", "90d", "all", "by"]);
    expect(completeUsage(["by", ""])).toEqual(["day", "agent", "model", "project", "session"]);
    expect(completeUsage(["7d", "by", "day", ""])).toEqual([]);
    expect(parseUsage(["by", "agent"])).toEqual({ groupBy: "agent" });
    await user.keyboard("{Escape}{Escape}?");
    const help = await screen.findByRole("dialog");
    const usageLines = within(help)
      .getAllByText(/^:usage/)
      .map((el) => el.closest("tr, li, div")?.textContent ?? "");
    expect(usageLines).toHaveLength(1);
    expect(usageLines[0]).toContain("[1d|7d|30d|90d|all]");
  });
});
