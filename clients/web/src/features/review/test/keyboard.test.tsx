// The review views from the keyboard alone (docs/keyboard.md, round 0): "Show the other N
// lines" leaves the focus on the diff, the turns panel takes the focus when it opens, keeps
// it when "Load older turns" goes and gives it back to its row when it closes, and wide
// diffs and usage tables are Tab stops the arrow keys scroll.

import type { FileDiff, UsageGroup, UsageRow } from "@agentcode/protocol";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { renderApp, savedServer } from "../../../test/render";
import { DIFF_LINE_LIMIT, DiffView } from "../diff/DiffView";
import { UsageTable } from "../usage/UsageTable";
import { sessionServer } from "./helpers";

type User = ReturnType<typeof userEvent.setup>;

afterEach(() => {
  vi.restoreAllMocks();
});

/** Presses Tab until `el` has the focus. */
async function tabTo(user: User, el: HTMLElement): Promise<void> {
  for (let i = 0; i < 80 && document.activeElement !== el; i++) await user.tab();
  expect(document.activeElement).toBe(el);
}

/** Makes elements matching `match` report content wider than themselves. */
function wide(match: (el: HTMLElement) => boolean) {
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    return match(this) ? 900 : 0;
  });
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    return match(this) ? 300 : 0;
  });
}

function bigDiff(n: number): FileDiff {
  const body = Array.from({ length: n }, (_, i) => `+line ${i}`).join("\n");
  return {
    path: "big.txt",
    change: "added",
    added: n,
    removed: 0,
    binary: false,
    unified: `@@ -0,0 +1,${n} @@\n${body}\n`,
  };
}

describe("a diff", () => {
  it("keeps the focus on the diff when Show the other lines goes away", async () => {
    const user = userEvent.setup();
    render(<DiffView file={bigDiff(DIFF_LINE_LIMIT + 20)} />);
    const more = screen.getByRole("button", { name: "Show the other 21 lines" });
    await tabTo(user, more);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByText(/Showing/)).toBeNull());
    const box = document.querySelector("[data-diff-rows]");
    expect(document.activeElement).toBe(box);
  });

  it("is no region while its lines fit, so a page of diffs is not a page of landmarks", () => {
    render(<DiffView file={bigDiff(3)} />);
    const box = document.querySelector<HTMLElement>("[data-diff-rows]") as HTMLElement;
    expect(box.hasAttribute("role")).toBe(false);
    expect(box.hasAttribute("aria-label")).toBe(false);
    expect(screen.queryByRole("region", { name: "Diff of big.txt" })).toBeNull();
    // The focus can still be handed to it from code (when "Show the other lines" goes).
    expect(box.tabIndex).toBe(-1);
  });

  it("is a named Tab stop while its lines are wider than the box", async () => {
    wide((el) => el.hasAttribute("data-diff-rows"));
    const user = userEvent.setup();
    render(<DiffView file={bigDiff(3)} />);
    await user.tab();
    const box = document.querySelector("[data-diff-rows]");
    expect(document.activeElement).toBe(box);
    expect(box?.getAttribute("aria-label")).toBe("Diff of big.txt");
  });
});

describe("a usage table", () => {
  it("is a Tab stop while it is wider than its box, and adds none otherwise", async () => {
    const group: UsageGroup = { key: "mock", label: "Mock", turns: 1, usage: {} };
    const props = {
      heading: "Agent",
      groups: [group],
      total: { ...group, key: "" },
      nameOf: (g: UsageGroup) => g.label ?? g.key,
      open: null,
      onOpen: null,
    };
    const user = userEvent.setup();
    const { unmount } = render(<UsageTable {...props} />);
    await user.tab();
    expect(document.activeElement).toBe(document.body);
    unmount();
    wide((el) => el.tagName === "DIV" && el.firstElementChild?.tagName === "TABLE");
    render(<UsageTable {...props} />);
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Usage by agent" }));
  });
});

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
    usage: {},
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

function turnsServer() {
  return sessionServer({
    handle: (req) => {
      if (req.method === "usage/summary") {
        return {
          groups: [{ key: "mock", label: "Mock Agent", turns: 2, usage: {} }],
          total: { key: "", turns: 2, usage: {} },
        };
      }
      if (req.method === "usage/turns") {
        return req.params.cursor === undefined
          ? { items: [ROWS[0]], next_cursor: "c1" }
          : { items: [ROWS[1]] };
      }
      return {};
    },
  });
}

describe("the turns panel", () => {
  it("takes the focus, keeps it when Load older goes, and returns it to its row", async () => {
    const { server } = turnsServer();
    window.location.hash = "#/usage";
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    const byAgent = await screen.findByRole("button", { name: "Agent" });
    await tabTo(user, byAgent);
    await user.keyboard("{Enter}");
    const row = await screen.findByRole("button", { name: "Mock Agent: show the turns" });
    await tabTo(user, row);
    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Turns behind Mock Agent" });
    expect(document.activeElement).toBe(panel);

    const older = await within(panel).findByRole("button", { name: "Load older turns" });
    await tabTo(user, older);
    await user.keyboard("{Enter}");
    await within(panel).findByText("Session title");
    expect(within(panel).queryByRole("button", { name: "Load older turns" })).toBeNull();
    expect(document.activeElement).toBe(panel);

    await tabTo(user, within(panel).getByRole("button", { name: "Close the turns" }));
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("region", { name: "Turns behind Mock Agent" })).toBeNull();
    expect(document.activeElement).toBe(row);
  });

  it("does not take the focus out of a date field typed in while it is open", async () => {
    const { server } = turnsServer();
    window.location.hash = "#/usage";
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    await user.selectOptions(await screen.findByLabelText("Period"), "custom");
    const byAgent = await screen.findByRole("button", { name: "Agent" });
    await tabTo(user, byAgent);
    await user.keyboard("{Enter}");
    const row = await screen.findByRole("button", { name: "Mock Agent: show the turns" });
    await tabTo(user, row);
    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Turns behind Mock Agent" });
    expect(document.activeElement).toBe(panel);
    // Typing a date changes what the panel shows; the caret stays in the field.
    const from = screen.getByLabelText("From") as HTMLInputElement;
    await tabTo(user, from);
    const turns = server.requests("usage/turns").length;
    for (const value of ["2025-12-01", "2025-12-15", "2026-01-01"]) {
      fireEvent.change(from, { target: { value } });
      await waitFor(() =>
        expect(screen.getByRole("region", { name: "Turns behind Mock Agent" })).toBeTruthy(),
      );
      expect(document.activeElement).toBe(from);
    }
    await waitFor(() => expect(server.requests("usage/turns").length).toBeGreaterThan(turns));
    expect(document.activeElement).toBe(from);
  });

  it("does not take the focus when it is shown again after reconnecting", async () => {
    const { server } = turnsServer();
    window.location.hash = "#/usage";
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    const byAgent = await screen.findByRole("button", { name: "Agent" });
    await tabTo(user, byAgent);
    await user.keyboard("{Enter}");
    const row = await screen.findByRole("button", { name: "Mock Agent: show the turns" });
    await tabTo(user, row);
    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Turns behind Mock Agent" });
    expect(document.activeElement).toBe(panel);
    const refresh = screen.getByRole("button", { name: "Refresh" });
    await tabTo(user, refresh);
    act(() => server.drop());
    await waitFor(() => expect(server.connections.length).toBe(2));
    const again = await screen.findByRole("region", { name: "Turns behind Mock Agent" });
    await waitFor(() => expect(within(again).queryByText("Loading turns…")).toBeNull());
    expect(again.contains(document.activeElement)).toBe(false);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Refresh" }));
  });

  it("returns the focus to the button that showed a session's rows", async () => {
    const { server, session } = turnsServer();
    window.location.hash = `#/s/${session.id}/usage`;
    renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    const show = await screen.findByRole("button", {
      name: "Show the server's rows for this session",
    });
    await tabTo(user, show);
    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Rows for this session" });
    expect(document.activeElement).toBe(panel);
    await tabTo(user, within(panel).getByRole("button", { name: "Close the turns" }));
    await user.keyboard("{Enter}");
    expect(document.activeElement?.textContent).toBe("Show the server's rows for this session");
  });
});
