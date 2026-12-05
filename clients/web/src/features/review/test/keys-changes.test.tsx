// The Vim keys of the Changes tab (docs/keyboard.md 3.7) and the commands `:diff` and
// `:revert` (3.10), through the rendered app: the two panes, opening and closing diffs, `]c`
// running across files, `]f` `[f`, `zh` `zl`, `R`, the commands with their completion from
// any tab of the session, and the keys being off.

import type { FileDiff } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { renderApp, savedServer } from "../../../test/render";
import { changesRequests } from "../shared/requests";
import { makeTurn, sessionServer } from "./helpers";

afterEach(() => changesRequests.done());

const FILES: FileDiff[] = [
  {
    path: "a.txt",
    change: "modified",
    added: 2,
    removed: 2,
    binary: false,
    unified: "@@ -1,4 +1,4 @@\n-one\n+uno\n two\n three\n-four\n+cuatro\n",
  },
  { path: "b.png", change: "added", added: 0, removed: 0, binary: true, unified: "" },
  {
    path: "c.txt",
    change: "added",
    added: 1,
    removed: 0,
    binary: false,
    unified: "@@ -0,0 +1 @@\n+new\n",
  },
];

const changes = (files: number) => ({ changes: { files, added: files, removed: 0 } });

function open(options: { hash?: string; keysOff?: boolean; scopes?: ("read" | "operate")[] }) {
  const { server, session } = sessionServer({
    ...(options.scopes !== undefined ? { scopes: options.scopes } : {}),
    turns: [
      makeTurn(0, { usage: changes(3) }),
      makeTurn(1, { usage: changes(0) }),
      makeTurn(2, { usage: changes(1) }),
    ],
    handle: (req) => (req.method === "workspace/diff" ? { files: FILES } : {}),
  });
  if (options.keysOff === true) window.localStorage.setItem("agentcode.web.keys.enabled", "off");
  window.location.hash = options.hash ?? `#/s/${session.id}/changes`;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return { server, session };
}

type User = ReturnType<typeof userEvent.setup>;
const active = () => document.activeElement as HTMLElement;
const message = () => screen.getByTestId("key-message").textContent;
const fileButton = (path: string) =>
  screen.getByRole("button", {
    name: new RegExp(`^${path.replace(".", "\\.")}: (show|hide) diff$`),
  });
const isOpen = (path: string) => fileButton(path).getAttribute("aria-expanded") === "true";
/** The change rows of a file, in order. */
const changeRows = (path: string) =>
  Array.from(
    (fileButton(path).closest("li") as HTMLElement).querySelectorAll<HTMLElement>(
      "[data-change-row]",
    ),
  );

async function ready() {
  await screen.findByRole("button", { name: "a.txt: show diff" });
  await screen.findByTestId("bottom-line");
}

/** From the turns pane, `l` into the files pane: the cursor on the first file. */
async function toFiles(user: User) {
  await user.keyboard("jl");
  expect(active()).toBe(fileButton("a.txt"));
}

describe("the Changes tab's keys", () => {
  it("has two panes: Enter on a turn shows its files, h and l move between them", async () => {
    const { server } = open({});
    await ready();
    const user = userEvent.setup();
    await user.keyboard("j");
    expect(active().textContent).toBe("Whole session");
    await user.keyboard("j");
    expect(active().textContent).toContain("Turn 1");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(active().getAttribute("aria-current")).toBe("true"));
    await waitFor(() =>
      expect(server.requests("workspace/diff").at(-1)?.params).toEqual(
        expect.objectContaining({ from: "trn_0001", to: "trn_0001" }),
      ),
    );
    await screen.findByRole("heading", { name: "Changes in turn 1" });
    await screen.findByRole("button", { name: "a.txt: show diff" });
    await user.keyboard("l");
    expect(active()).toBe(fileButton("a.txt"));
    await user.keyboard("j");
    expect(active()).toBe(fileButton("b.png"));
    await user.keyboard("h");
    expect(active().textContent).toContain("Turn 1");
    await user.keyboard("l");
    expect(active()).toBe(fileButton("b.png"));
  });

  it("opens and closes diffs: Enter, za, zo, zc, zR, zM", async () => {
    open({});
    await ready();
    const user = userEvent.setup();
    await toFiles(user);
    await user.keyboard("{Enter}");
    expect(isOpen("a.txt")).toBe(true);
    await user.keyboard("za");
    expect(isOpen("a.txt")).toBe(false);
    await user.keyboard("zo");
    expect(isOpen("a.txt")).toBe(true);
    // Inside the diff, its changes are rows; zc from one closes the file, the cursor on it.
    await user.keyboard("j");
    expect(active()).toBe(changeRows("a.txt")[0]);
    await user.keyboard("zc");
    expect(isOpen("a.txt")).toBe(false);
    expect(active()).toBe(fileButton("a.txt"));
    await user.keyboard("zR");
    expect(["a.txt", "b.png", "c.txt"].map(isOpen)).toEqual([true, true, true]);
    await user.keyboard("zM");
    expect(["a.txt", "b.png", "c.txt"].map(isOpen)).toEqual([false, false, false]);
  });

  it("]c and [c go from change to change, across files, opening the next diff", async () => {
    open({});
    await ready();
    const user = userEvent.setup();
    await toFiles(user);
    // From a closed file's row: its diff opens, the cursor on its first change.
    await user.keyboard("]c");
    await waitFor(() => expect(active()).toBe(changeRows("a.txt")[0]));
    expect(active().getAttribute("data-keys-copy")).toBe("-one\n+uno");
    await user.keyboard("]c");
    expect(active()).toBe(changeRows("a.txt")[1]);
    // a.txt has run out; b.png has no text changes; c.txt opens.
    await user.keyboard("]c");
    await waitFor(() => expect(active()).toBe(changeRows("c.txt")[0]));
    expect(isOpen("b.png")).toBe(false);
    await user.keyboard("]c");
    expect(message()).toBe("No more changes");
    await user.keyboard("[[c");
    expect(active()).toBe(changeRows("a.txt")[1]);
    await user.keyboard("2[[c");
    expect(active()).toBe(changeRows("a.txt")[0]);
    // [c into a closed diff opens it at its last change.
    await user.keyboard("zcG");
    expect(isOpen("a.txt")).toBe(false);
    expect(active()).toBe(changeRows("c.txt")[0]);
    await user.keyboard("za");
    expect(isOpen("c.txt")).toBe(false);
    expect(active()).toBe(fileButton("c.txt"));
    await user.keyboard("[[c");
    await waitFor(() => expect(active()).toBe(changeRows("a.txt")[1]));
  });

  it("]f and [f go from file to file; zh and zl scroll the diff sideways", async () => {
    open({});
    await ready();
    const user = userEvent.setup();
    await toFiles(user);
    await user.keyboard("]f");
    expect(active()).toBe(fileButton("b.png"));
    await user.keyboard("]f");
    expect(active()).toBe(fileButton("c.txt"));
    await user.keyboard("]f");
    expect(active()).toBe(fileButton("c.txt"));
    await user.keyboard("2[[f");
    expect(active()).toBe(fileButton("a.txt"));
    await user.keyboard("]c");
    await waitFor(() => expect(active()).toBe(changeRows("a.txt")[0]));
    // From a change, [f goes to its own file first.
    await user.keyboard("[[f");
    expect(active()).toBe(fileButton("a.txt"));

    await user.keyboard("j");
    const box = active().closest("[data-diff-rows]") as HTMLElement;
    let left = 0;
    Object.defineProperty(box, "scrollLeft", {
      configurable: true,
      get: () => left,
      set: (v: number) => {
        left = v;
      },
    });
    await user.keyboard("zl");
    expect(left).toBeGreaterThan(0);
    const one = left;
    await user.keyboard("2zl");
    expect(left).toBe(3 * one);
    await user.keyboard("zh");
    expect(left).toBe(2 * one);
  });

  it("R reloads the changes", async () => {
    const { server } = open({});
    await ready();
    const before = server.requests("workspace/diff").length;
    const user = userEvent.setup();
    await user.keyboard("R");
    await waitFor(() => expect(server.requests("workspace/diff").length).toBe(before + 1));
  });

  it("does nothing with the keys off: no rows, no bottom line", async () => {
    open({ keysOff: true });
    await screen.findByRole("button", { name: "a.txt: show diff" });
    expect(screen.queryByTestId("bottom-line")).toBeNull();
    const user = userEvent.setup();
    await user.keyboard("jlza]c");
    expect(isOpen("a.txt")).toBe(false);
    expect(fileButton("a.txt").hasAttribute("tabindex")).toBe(false);
  });
});

describe(":diff", () => {
  it("runs from the conversation tab: the Changes tab at that turn, the cursor on it", async () => {
    const { server, session } = open({ hash: "#/s/ses_0001" });
    await screen.findByLabelText("Prompt");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    // Completes the turns that have changes (turn 2 changed nothing).
    await user.keyboard(":diff {Tab}");
    const line = screen.getByTestId("command-line") as HTMLInputElement;
    expect(
      within(screen.getByTestId("command-completions"))
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["1", "3"]);
    await user.clear(line);
    await user.keyboard("diff 3{Enter}");
    await waitFor(() => expect(window.location.hash).toBe(`#/s/${session.id}/changes`));
    await screen.findByRole("heading", { name: "Changes in turn 3" });
    await waitFor(() => expect(active().textContent).toContain("Turn 3"));
    expect(active().getAttribute("aria-current")).toBe("true");
    await waitFor(() =>
      expect(server.requests("workspace/diff").at(-1)?.params).toEqual(
        expect.objectContaining({ from: "trn_0003" }),
      ),
    );
    // Without a turn: the whole session.
    await user.keyboard(":diff{Enter}");
    await screen.findByRole("heading", { name: "Changes since the session began" });
    await waitFor(() => expect(active().textContent).toBe("Whole session"));
    await user.keyboard(":diff 9{Enter}");
    expect(message()).toBe("No turn 9 here");
  });

  it("is not available outside a session", async () => {
    open({ hash: "#/usage" });
    await screen.findByRole("heading", { name: "Usage" });
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard(":diff 1{Enter}");
    expect(message()).toBe("Not available here: :diff");
  });
});

describe(":revert", () => {
  it("opens the revert dialog, which asks; it never reverts by itself", async () => {
    const { server } = open({ hash: "#/s/ses_0001/usage" });
    await screen.findByRole("region", { name: "Session usage" });
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard(":revert {Tab}");
    expect(
      within(screen.getByTestId("command-completions"))
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["1", "2", "3"]);
    await user.clear(screen.getByTestId("command-line"));
    await user.keyboard("revert 2{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Revert to before turn 2" });
    // The focus is on nothing that reverts: Enter does not revert.
    await user.keyboard("{Enter}");
    expect(server.requests("workspace/revert")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    // Without a turn: the latest one.
    await user.keyboard(":revert{Enter}");
    await screen.findByRole("dialog", { name: "Revert to before turn 3" });
    await user.keyboard("{Escape}");
    expect(server.requests("workspace/revert")).toHaveLength(0);
  });

  it("says why when it cannot revert", async () => {
    open({ hash: "#/s/ses_0001/changes", scopes: ["read"] });
    await ready();
    const user = userEvent.setup();
    await user.keyboard(":revert 1{Enter}");
    expect(message()).toBe("Reverting needs the operate scope");
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
