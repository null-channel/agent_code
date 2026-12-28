import { ERROR_CODES } from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { LayoutStore } from "../../../app/layout";
import { openSession } from "../../composer/test-session";
import { toolCall } from "../../timeline/test-builders";
import { HAND_BUILT, makeTurn } from "./helpers";

afterEach(() => vi.unstubAllGlobals());

function wideWindow() {
  vi.stubGlobal("matchMedia", (query: string) => ({
    media: query,
    matches: query.startsWith("(min-width:"),
    addEventListener() {},
    removeEventListener() {},
  }));
}

const pane = () => screen.getByRole("complementary", { name: "Turn changes" });

it("previews the focused file as j and k move through turn changes", async () => {
  wideWindow();
  const s = await openSession({
    turns: [makeTurn(0)],
    checkpoints: true,
    handler: (req) => (req.method === "workspace/diff" ? { files: HAND_BUILT } : {}),
  });
  const panel = within(pane());
  const first = await panel.findByRole("button", { name: "src/lib.rs" });
  const second = panel.getByRole("button", { name: "src/new_name.rs" });
  const user = userEvent.setup();
  first.focus();
  await user.keyboard("j");
  expect(document.activeElement).toBe(second);
  expect(second.getAttribute("aria-pressed")).toBe("true");
  expect(panel.getByRole("table", { name: "Diff of src/new_name.rs" })).toBeTruthy();
  await user.keyboard("k");
  expect(document.activeElement).toBe(first);
  expect(first.getAttribute("aria-pressed")).toBe("true");
  expect(panel.getByRole("table", { name: "Diff of src/lib.rs" })).toBeTruthy();
  expect(s.calls("workspace/diff")).toHaveLength(1);
});

it("groups streamed patches by workspace-relative path and keeps outside paths intact", async () => {
  wideWindow();
  const running = makeTurn(0, { status: "running" });
  const s = await openSession({ turns: [running] });
  const root = s.session.workspace.path;
  const patch = { type: "diff", added: 1, removed: 0, truncated: false };
  act(() =>
    s.event("item.started", {
      item: toolCall(running, "edit", [
        { ...patch, path: "src/lib.rs", unified: "@@ -0,0 +1 @@\n+first\n" },
        { ...patch, path: `${root}/src/lib.rs`, unified: "@@ -0,0 +1 @@\n+latest\n" },
        { ...patch, path: `${root}-other/src/lib.rs`, unified: "" },
      ]),
    }),
  );
  const panel = within(pane());
  const table = await panel.findByRole("table", { name: "Diff of src/lib.rs" });
  expect(table.textContent).toContain("latest");
  expect(panel.getAllByText("src/lib.rs")).toHaveLength(2);
  expect(panel.getByRole("button", { name: `${root}-other/src/lib.rs` })).toBeTruthy();
  expect(panel.queryByText(`${root}/src/lib.rs`)).toBeNull();
});

it("shows streamed edits, then the full checkpoint diff without moving out of Conversation", async () => {
  wideWindow();
  const running = makeTurn(0, { status: "running" });
  const s = await openSession({
    turns: [running],
    checkpoints: true,
    handler: (req) => (req.method === "workspace/diff" ? { files: HAND_BUILT } : {}),
  });
  expect(within(pane()).getByText("Waiting for file changes…")).toBeTruthy();
  act(() =>
    s.event("item.started", {
      item: toolCall(running, "edit", [
        {
          type: "diff",
          path: "preview.txt",
          added: 1,
          removed: 0,
          unified: "@@ -0,0 +1 @@\n+first draft\n",
          truncated: true,
        },
      ]),
    }),
  );
  expect(await within(pane()).findByRole("table", { name: "Diff of preview.txt" })).toBeTruthy();
  expect(within(pane()).getByText(/shortened/)).toBeTruthy();
  expect(s.calls("workspace/diff")).toHaveLength(0);
  act(() => s.event("turn.completed", { turn: makeTurn(0) }));
  await within(pane()).findByRole("table", { name: "Diff of src/lib.rs" });
  expect(s.calls("workspace/diff")).toEqual([
    { session_id: running.session_id, from: running.id, to: running.id, comparison: "branch" },
  ]);
  expect(within(pane()).queryByText("preview.txt")).toBeNull();
  await userEvent.click(within(pane()).getByRole("button", { name: "logo.png" }));
  expect(within(pane()).getByText(/Binary file added/)).toBeTruthy();
  expect(screen.getByRole("tab", { name: "Conversation" }).getAttribute("aria-selected")).toBe(
    "true",
  );
});

it.each(["before", "after"] as const)(
  "handles a missing %s checkpoint after a fresh clone",
  async (side) => {
    wideWindow();
    const turn = makeTurn(2);
    const s = await openSession({
      turns: [turn],
      checkpoints: true,
      handler: (req) => {
        if (req.method === "workspace/diff") {
          throw {
            code: ERROR_CODES.not_found,
            message: "missing",
            data: { id: turn.checkpoint?.[side] },
          };
        }
        return {};
      },
    });
    const panel = within(pane());
    await panel.findByText(/full diff is unavailable/i);
    expect(panel.queryByRole("alert")).toBeNull();
    expect(panel.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(panel.queryByText("No files changed in this turn.")).toBeNull();
    act(() =>
      s.event("item.completed", {
        item: toolCall(turn, "edit", [{ type: "diff", ...HAND_BUILT[0] }]),
      }),
    );
    expect(await panel.findByRole("table", { name: "Diff of src/lib.rs" })).toBeTruthy();
  },
);

it("keeps unrelated lookup errors retryable", async () => {
  wideWindow();
  const turn = makeTurn(2);
  let missingSession = true;
  await openSession({
    turns: [turn],
    checkpoints: true,
    handler: (req) => {
      if (req.method !== "workspace/diff") return {};
      if (missingSession)
        throw {
          code: ERROR_CODES.not_found,
          message: "Session missing",
          data: { id: turn.session_id },
        };
      return { files: [] };
    },
  });
  const panel = within(pane());
  expect((await panel.findByRole("alert")).textContent).toBe("Session missing");
  missingSession = false;
  await userEvent.click(panel.getByRole("button", { name: "Retry" }));
  expect(await panel.findByText("No files changed in this turn.")).toBeTruthy();
});

it("moves left from the conversation to changes and right back on wide windows", async () => {
  wideWindow();
  await openSession();
  const timeline = await screen.findByTestId("timeline");
  const user = userEvent.setup();
  screen.getByRole("main").focus();
  await user.keyboard("h");
  await waitFor(() => expect(pane().contains(document.activeElement)).toBe(true));
  await user.keyboard("l");
  await waitFor(() => expect(timeline.contains(document.activeElement)).toBe(true));
});

it("toggles the two panes independently, remembers both and preserves the prompt", async () => {
  wideWindow();
  await openSession();
  const user = userEvent.setup();
  const prompt = await screen.findByLabelText("Prompt");
  await user.click(prompt);
  await user.keyboard("gc gb draft");
  expect(pane()).toBeTruthy();
  await user.keyboard("{Escape}{Escape}");
  pane().focus();
  await user.keyboard("gc");
  expect(screen.queryByRole("complementary", { name: "Turn changes" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Show changes" }));
  await user.keyboard("gb");
  expect(screen.queryByTestId("sidebar")).toBeNull();
  expect(new LayoutStore(localStorage).getSnapshot()).toMatchObject({
    changesVisible: false,
    sidebarVisible: false,
  });
  await user.keyboard("gcgb");
  expect(pane()).toBeTruthy();
  expect(screen.getByTestId("sidebar")).toBeTruthy();
  expect(prompt.textContent).toContain("gc gb draft");
});

it("starts compact on narrow screens and toggles the open drawer with the same key", async () => {
  await openSession();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Show changes" }));
  expect(pane()).toBeTruthy();
  await user.keyboard("gb");
  const drawer = screen.getByTestId("sidebar-drawer");
  await within(drawer).findByRole("button", { name: "Close sidebar" });
  await user.keyboard("gb");
  await waitFor(() =>
    expect(within(drawer).queryByRole("button", { name: "Close sidebar" })).toBeNull(),
  );
  expect(pane()).toBeTruthy();
});
