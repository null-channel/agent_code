// The Changes tab: diffs by turn and for the whole session, the revert flow for agents that
// can and cannot rewind (one of them the recorded `revert` scenario), and projects without
// checkpoints.

import { ERROR_CODES, type FileDiff } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { loadTranscript } from "../../../test/fixtures";
import { renderApp, savedServer } from "../../../test/render";
import { ScenarioServer } from "../../../test/scenario-server";
import { HAND_BUILT, intercept, makeTurn, sessionServer, tid } from "./helpers";

type User = ReturnType<typeof userEvent.setup>;

function openTab(
  connectorFor: (url: string) => import("@agentcode/client").Connector,
  tab = "changes",
) {
  window.location.hash = `#/s/ses_0001/${tab}`;
  return renderApp({ connectorFor, saved: [savedServer()] });
}

/** The prompts the recording sent, in order. */
function recordedPrompts(scenario: string): string[] {
  return loadTranscript(scenario).records.flatMap((r) =>
    r.type === "message" && r.dir === "to_server" && r.message.method === "turn/start"
      ? [((r.message.params as { input: { text: string }[] }).input[0]?.text ?? "") as string]
      : [],
  );
}

async function sendPrompt(user: User, text: string) {
  const box = await screen.findByLabelText("Prompt");
  await user.click(box);
  await user.paste(text);
  await user.click(screen.getByRole("button", { name: "Send" }));
}

const REVERT_PREVIEW: FileDiff[] = [
  {
    path: "new.txt",
    change: "added",
    added: 1,
    removed: 0,
    binary: false,
    unified: "@@ -0,0 +1 @@\n+x\n",
  },
  {
    path: "notes.txt",
    change: "modified",
    added: 2,
    removed: 2,
    binary: false,
    unified: "@@ -1,2 +1,2 @@\n-a\n-b\n+c\n+d\n",
  },
];

describe("the Changes tab", () => {
  it("reverts the recorded scenario: files and conversation, for an agent that can rewind", async () => {
    const scenario = new ScenarioServer(loadTranscript("revert"));
    const diffs: Record<string, unknown>[] = [];
    const connectorFor = () =>
      intercept(scenario.connector, (method, params) => {
        if (method !== "workspace/diff") return undefined;
        diffs.push(params);
        return { files: params.from === "trn_0002" ? REVERT_PREVIEW : HAND_BUILT };
      });
    window.location.hash = "#/s/ses_0001";
    renderApp({ connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    await screen.findByRole("heading", { level: 1, name: "Revert" });

    // Play the recorded turns: the second and third ask for permission.
    const [first, second, third] = recordedPrompts("revert");
    await sendPrompt(user, first as string);
    await waitFor(() => expect(scenario.nextRequest).toBe("turn/start"));
    for (const prompt of [second, third]) {
      await waitFor(() => expect(screen.queryByRole("button", { name: "Interrupt" })).toBeNull());
      await sendPrompt(user, prompt as string);
      const card = await screen.findByRole("region", { name: "Permission request" });
      await user.click(within(card).getByRole("button", { name: "Allow once" }));
      await waitFor(() =>
        expect(screen.queryByRole("region", { name: "Permission request" })).toBeNull(),
      );
    }
    await waitFor(() => expect(scenario.nextRequest).toBe("workspace/revert"));

    await user.click(screen.getByRole("tab", { name: "Changes" }));
    const nav = await screen.findByRole("navigation", { name: "Turns" });
    expect(within(nav).getAllByRole("listitem")).toHaveLength(3);
    // The whole session's diff.
    await screen.findByRole("list", { name: "Changed files" });
    expect(diffs[0]).toEqual({ session_id: "ses_0001", comparison: "branch" });

    await user.click(screen.getByRole("button", { name: "Revert to before turn 2" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert to before turn 2" });
    await within(dialog).findByText("new.txt");
    expect(within(dialog).getByText("notes.txt")).toBeTruthy();
    expect(diffs.at(-1)).toEqual({
      session_id: "ses_0001",
      from: "trn_0002",
      comparison: "workspace",
    });
    expect(dialog.querySelector("[data-rewind]")?.getAttribute("data-rewind")).toBe("conversation");
    expect(dialog.textContent).toContain("turns 2 to 3 will be undone");

    await user.click(within(dialog).getByRole("button", { name: "Revert files and conversation" }));
    const done = await screen.findByRole("dialog", { name: "Reverted" });
    expect(within(done).getByRole("list", { name: "Restored files" }).textContent).toBe(
      "new.txtnotes.txt",
    );
    expect(done.textContent).toContain("The conversation was rewound: Turn 2, Turn 3 undone.");
    // The scenario server compared the call with the recording (no files_only).
    expect(scenario.errors).toEqual([]);
    expect(scenario.received.find((r) => r.method === "workspace/revert")?.params).toEqual(
      expect.objectContaining({ session_id: "ses_0001", to_turn: "trn_0002" }),
    );
    expect(
      scenario.received.find((r) => r.method === "workspace/revert")?.params,
    ).not.toHaveProperty("files_only");
    await user.click(within(done).getByRole("button", { name: "Done" }));

    // The `turns.rewound` event marks the undone turns.
    await waitFor(() => expect(within(nav).getAllByText("undone")).toHaveLength(2));
    expect(scenario.nextRequest).toBe("turn/start");
  });

  it("reverts files only for an agent that cannot rewind", async () => {
    const { server } = sessionServer({
      capabilities: { rewind: "none" },
      turns: [makeTurn(0), makeTurn(1), makeTurn(2)],
      handle: (req) => {
        if (req.method === "workspace/diff") return { files: REVERT_PREVIEW };
        if (req.method === "workspace/revert") {
          return {
            conversation_rewound: false,
            files: ["new.txt", "notes.txt"],
            rewound_turn_ids: [],
          };
        }
        return {};
      },
    });
    openTab(server.connectorFor);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Revert to before turn 2" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert to before turn 2" });
    expect(dialog.querySelector("[data-rewind]")?.getAttribute("data-rewind")).toBe("files_only");
    expect(dialog.textContent).toContain("this agent cannot rewind its conversation");
    expect(
      within(dialog).queryByRole("button", { name: "Revert files and conversation" }),
    ).toBeNull();
    await within(dialog).findByText("new.txt");

    await user.click(within(dialog).getByRole("button", { name: "Revert files only" }));
    const done = await screen.findByRole("dialog", { name: "Reverted" });
    expect(done.textContent).toContain("The conversation was not rewound.");
    expect(server.requests("workspace/revert")[0]?.params).toEqual(
      expect.objectContaining({ session_id: "ses_0001", to_turn: "trn_0002", files_only: true }),
    );
  });

  it("shows the error when the revert is refused, and cancelling calls nothing", async () => {
    const { server } = sessionServer({
      turns: [makeTurn(0), makeTurn(1)],
      handle: (req) => {
        if (req.method === "workspace/diff") return { files: [] };
        if (req.method === "workspace/revert") {
          throw { code: ERROR_CODES.conflict, message: "a turn is running" };
        }
        return {};
      },
    });
    openTab(server.connectorFor);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Revert to before turn 1" }));
    let dialog = await screen.findByRole("dialog");
    await within(dialog).findByText("No files differ from before this turn.");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(server.requests("workspace/revert")).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "Revert to before turn 1" }));
    dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Revert files and conversation" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("a turn is running");
  });

  it("shows one turn's diff, rewound turns as undone, and no revert to a rewound turn", async () => {
    const { server } = sessionServer({
      turns: [
        makeTurn(0, { usage: { changes: { files: 2, added: 3, removed: 1 } } }),
        makeTurn(1, { rewound: true }),
      ],
      handle: (req) =>
        req.method === "workspace/diff"
          ? { files: req.params.from === undefined ? [] : HAND_BUILT }
          : {},
    });
    openTab(server.connectorFor);
    const user = userEvent.setup();
    await screen.findByText("No files changed.");
    const nav = screen.getByRole("navigation", { name: "Turns" });
    expect(within(nav).getByText("undone")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Revert to before turn 2" })).toBeNull();
    expect(screen.getByRole("button", { name: "Revert to before turn 1" })).toBeTruthy();

    await user.click(within(nav).getByRole("button", { name: /^Turn 1/ }));
    await screen.findByRole("region", { name: "Changes in turn 1" });
    const list = await screen.findByRole("list", { name: "Changed files" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);
    expect(server.requests("workspace/diff").at(-1)?.params).toEqual({
      session_id: "ses_0001",
      comparison: "branch",
      from: tid(1),
      to: tid(1),
    });
    expect(list.textContent).toContain("src/old_name.rs → src/new_name.rs");
    expect(list.textContent).toContain("binary");
  });

  it("offers no revert without the operate scope", async () => {
    const { server } = sessionServer({
      scopes: ["read"],
      turns: [makeTurn(0)],
      handle: (req) => (req.method === "workspace/diff" ? { files: HAND_BUILT } : {}),
    });
    openTab(server.connectorFor);
    await screen.findByRole("list", { name: "Changed files" });
    expect(screen.queryByRole("button", { name: /Revert to before/ })).toBeNull();
  });
});

describe("a project without checkpoints", () => {
  it("says so when the server takes no checkpoints, and asks for no diff", async () => {
    const { server } = sessionServer({
      checkpoints: false,
      turns: [makeTurn(0, { checkpoint: false })],
    });
    openTab(server.connectorFor);
    expect(await screen.findByText("No checkpoints for this project")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Revert/ })).toBeNull();
    expect(server.requests("workspace/diff")).toHaveLength(0);
  });

  it("says so when the session's turns have no checkpoints", async () => {
    const { server } = sessionServer({ turns: [makeTurn(0, { checkpoint: false })] });
    openTab(server.connectorFor);
    expect(await screen.findByText("No checkpoints for this project")).toBeTruthy();
    expect(server.requests("workspace/diff")).toHaveLength(0);
  });

  it("says so when workspace/diff answers that the project has no checkpoints", async () => {
    const { server } = sessionServer({
      handle: (req) => {
        if (req.method === "workspace/diff") {
          throw {
            code: ERROR_CODES.unsupported,
            message: "no checkpoints",
            data: { capability: "workspace.checkpoints" },
          };
        }
        return {};
      },
    });
    openTab(server.connectorFor);
    expect(await screen.findByText("No checkpoints for this project")).toBeTruthy();
  });

  it("says so for the recorded tool_diff scenario, which has none", async () => {
    const scenario = new ScenarioServer(loadTranscript("tool_diff"));
    window.location.hash = `#/s/${scenario.session.id}`;
    renderApp({ connectorFor: scenario.connectorFor, saved: [savedServer()] });
    const user = userEvent.setup();
    await screen.findByRole("heading", { level: 1 });
    await sendPrompt(user, recordedPrompts("tool_diff")[0] as string);
    await waitFor(() => expect(scenario.done).toBe(true));
    await user.click(screen.getByRole("tab", { name: "Changes" }));
    expect(await screen.findByText("No checkpoints for this project")).toBeTruthy();
    expect(scenario.errors).toEqual([]);
  });
});

it("defaults to the branch diff after a switch and can show the full checkout", async () => {
  const { server } = sessionServer({
    turns: [makeTurn(0)],
    handle: (req) => {
      if (req.method !== "workspace/diff") return {};
      return {
        files: req.params.comparison === "branch" ? REVERT_PREVIEW.slice(0, 1) : REVERT_PREVIEW,
        branch_switch: {
          from: "old",
          to: "feature",
          base_ref: "origin/trunk",
          merge_base: "1234567890",
          comparison: req.params.comparison,
        },
      };
    },
  });
  openTab(server.connectorFor);
  const user = userEvent.setup();
  await screen.findByRole("heading", { name: "Branch changes" });
  expect(screen.getByText("origin/trunk")).toBeTruthy();
  expect(screen.queryByText("notes.txt")).toBeNull();
  await user.selectOptions(screen.getByRole("combobox", { name: "Compare" }), "workspace");
  await screen.findByText("notes.txt");
  expect(server.requests("workspace/diff").at(-1)?.params.comparison).toBe("workspace");
  await user.selectOptions(screen.getByRole("combobox", { name: "Compare" }), "branch");
  await waitFor(() => expect(screen.queryByText("notes.txt")).toBeNull());
});

it("labels the full workspace diff when the branches have no known merge base", async () => {
  const { server } = sessionServer({
    turns: [makeTurn(0)],
    handle: (req) =>
      req.method === "workspace/diff"
        ? {
            files: REVERT_PREVIEW,
            branch_switch: {
              from: "old",
              to: "other",
              comparison: "workspace",
              base_ref: null,
              merge_base: null,
            },
          }
        : {},
  });
  openTab(server.connectorFor);
  await screen.findByText(/No merge base available/);
  expect(screen.getByText("notes.txt")).toBeTruthy();
  expect(screen.queryByRole("combobox", { name: "Compare" })).toBeNull();
});

it("warns with the full restore scope even while reviewing the smaller branch diff", async () => {
  const { server } = sessionServer({
    turns: [makeTurn(0)],
    handle: (req) => {
      if (req.method !== "workspace/diff") return {};
      return {
        files: req.params.comparison === "workspace" ? REVERT_PREVIEW : REVERT_PREVIEW.slice(0, 1),
        branch_switch: {
          from: "stale",
          to: "feature",
          base_ref: "origin/trunk",
          merge_base: "1234567890",
          comparison: req.params.comparison,
        },
      };
    },
  });
  openTab(server.connectorFor);
  const user = userEvent.setup();
  await screen.findByRole("heading", { name: "Branch changes" });
  await user.click(screen.getByRole("button", { name: "Revert to before turn 1" }));
  const dialog = within(await screen.findByRole("dialog"));
  const warning = await dialog.findByRole("alert");
  expect(warning.textContent).toContain("branch switch");
  expect(warning.textContent).toContain("stale");
  expect(warning.textContent).toContain("feature");
  expect(warning.textContent).toContain("2 files will change");
  expect(dialog.getByText("notes.txt")).toBeTruthy();
  await user.click(dialog.getByRole("button", { name: "Cancel" }));
  expect(server.requests("workspace/revert")).toHaveLength(0);
});

it("waits for a successful workspace preview before allowing a revert", async () => {
  let fail = true;
  const { server } = sessionServer({
    turns: [makeTurn(0)],
    handle: (req) => {
      if (req.method !== "workspace/diff") return {};
      if (fail && req.params.comparison === "workspace") {
        throw { code: ERROR_CODES.conflict, message: "Cannot preview" };
      }
      return { files: REVERT_PREVIEW };
    },
  });
  openTab(server.connectorFor);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Revert to before turn 1" }));
  const dialog = within(await screen.findByRole("dialog"));
  await dialog.findByText("Cannot preview");
  const revert = dialog.getByRole("button", { name: /Revert files/ });
  expect(revert).toHaveProperty("disabled", true);
  fail = false;
  await user.click(dialog.getByRole("button", { name: "Retry preview" }));
  await dialog.findByText("notes.txt");
  expect(revert).toHaveProperty("disabled", false);
  expect(dialog.queryByRole("alert")).toBeNull();
});
