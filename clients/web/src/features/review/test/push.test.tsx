// The Push control on a session's changes (docs/machines-and-git.md, section 7): shown only
// when the session's computer can push and the status has a remote; its label from the
// status; the dialog that lists what will be committed and pushed and takes the message;
// pushing, a failed push (asked for and automatic), "Push after every turn", "Open pull
// request", the status read again, the changes beside the conversation, and `:push` and
// `:pr`.

import type { Machine, WorkspaceStatusResult } from "@agentcode/protocol";
import { ERROR_CODES } from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Received } from "../../../test/fake-server";
import { renderApp, savedServer } from "../../../test/render";
import { suggestCommitMessage } from "../push/commit-message";
import { resetPushState } from "../push/state";
import { makeTurn, type SessionServerOptions, sessionServer } from "./helpers";

afterEach(() => {
  resetPushState();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Returned by a test's `handle`: the request is not answered (yet). */
const SILENT = Symbol("silent");

const WORKTREE = {
  mode: "worktree",
  path: "/wt",
  branch: "agentcode/review",
  base_ref: "main",
} as const;
const REMOTE = { url: "git@github.com:me/project.git", key: "github.com/me/project" };

/** A status with a remote, three changed files and nothing unpushed; undefined leaves a member out. */
function status(
  over: { [K in keyof WorkspaceStatusResult]?: WorkspaceStatusResult[K] | undefined } = {},
): WorkspaceStatusResult {
  const out: Record<string, unknown> = {
    git: true,
    branch: "agentcode/review",
    remote: REMOTE,
    changed: 3,
    published: true,
    ahead: 0,
    behind: 0,
  };
  for (const [k, v] of Object.entries(over)) {
    if (v === undefined) delete out[k];
    else out[k] = v;
  }
  return out as unknown as WorkspaceStatusResult;
}

interface OpenOptions extends Omit<SessionServerOptions, "handle"> {
  readonly status?: () => WorkspaceStatusResult;
  /** What `workspace/status` adds when it is asked with `detail`. */
  readonly detail?: () => Partial<WorkspaceStatusResult>;
  readonly handle?: (req: Received) => unknown;
  readonly hash?: string;
}

function open(options: OpenOptions = {}) {
  const { status: statusOf, detail, handle, hash, ...rest } = options;
  const { server, session } = sessionServer({
    push: true,
    turns: [makeTurn(0)],
    ...rest,
    handle: (req) => {
      const answer = handle?.(req);
      if (answer === SILENT) return undefined;
      if (answer !== undefined) return answer;
      if (req.method === "workspace/status") {
        const plain = (statusOf ?? (() => status()))();
        const asked = (req.params as { detail?: boolean } | undefined)?.detail === true;
        return asked ? { ...plain, ...detail?.() } : plain;
      }
      if (req.method === "workspace/diff") return { files: [] };
      return {};
    },
  });
  window.location.hash = hash ?? `#/s/${session.id}/changes`;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  let seq = 10;
  return {
    server,
    session,
    event(type: string, data: unknown) {
      seq += 1;
      server.event({
        scope: "session",
        session_id: session.id,
        seq,
        ts: `2026-01-01T01:00:${String(seq).padStart(2, "0")}.000Z`,
        type,
        data,
      });
    },
  };
}

const pushButton = () => screen.findByTestId("push-button");

/** The dialog that the Push button opens, once it has read what will be pushed. */
async function pushDialog(name = "Push") {
  const dialog = await screen.findByRole("dialog", { name });
  await waitFor(() => expect(within(dialog).queryByText(/^Loading/)).toBeNull());
  return within(dialog);
}

const confirm = () => screen.getByTestId("push-confirm") as HTMLButtonElement;

/** The requests for the status with `detail`. */
function detailRequests(server: { requests(method: string): readonly Received[] }) {
  return server
    .requests("workspace/status")
    .filter((r) => (r.params as { detail?: boolean }).detail === true);
}

const FILES = [
  { path: "docs/notes.md", change: "added" },
  { path: "src/main.rs", change: "modified" },
  { path: "src/old.rs", change: "deleted" },
];

const COMMITS = [
  {
    id: "c".repeat(40),
    subject: "Parse the header",
    author: "Ann",
    at: "2026-01-01T00:59:00.000Z",
  },
  { id: "d".repeat(40), subject: "Add the parser", author: "Ann", at: "2026-01-01T00:58:00.000Z" },
];

describe("the Push button", () => {
  it("is not there when the computer cannot push, and nothing is asked", async () => {
    const { server } = open({ push: false });
    await screen.findByRole("heading", { name: "Changes since the session began" });
    await waitFor(() => expect(server.requests("workspace/diff").length).toBeGreaterThan(0));
    expect(screen.queryByTestId("push-control")).toBeNull();
    expect(server.requests("workspace/status")).toHaveLength(0);
  });

  it("is not there without a remote or a git repository", async () => {
    const { server } = open({ status: () => status({ remote: undefined }) });
    await waitFor(() => expect(server.requests("workspace/status")).toHaveLength(1));
    await screen.findByRole("heading", { name: "Changes since the session began" });
    expect(screen.queryByTestId("push-control")).toBeNull();
  });

  it("says what it will do, from the status", async () => {
    let current = status({ changed: 1 });
    const { server, event } = open({ status: () => current });
    expect((await pushButton()).textContent).toBe("Commit 1 file and push");
    current = status({ changed: 0, ahead: 2 });
    act(() => event("turn.started", { turn: makeTurn(1, { status: "running" }) }));
    await waitFor(() => expect(server.requests("workspace/status")).toHaveLength(2));
    await waitFor(() => expect(screen.getByTestId("push-button").textContent).toBe("Push"));
    // Disabled while the turn runs.
    expect((screen.getByTestId("push-button") as HTMLButtonElement).disabled).toBe(true);
    current = status({ changed: 0, ahead: 0 });
    act(() => event("turn.completed", { turn: makeTurn(1) }));
    await waitFor(() => expect(screen.getByTestId("push-button").textContent).toBe("Pushed"));
    expect((screen.getByTestId("push-button") as HTMLButtonElement).disabled).toBe(true);
    current = status({ changed: 0, published: false, ahead: undefined, behind: undefined });
    act(() => event("workspace.pushed", { branch: "agentcode/review", pushed: false }));
    await waitFor(() => expect(screen.getByTestId("push-button").textContent).toBe("Push"));
  });

  it("previews a worktree rebase and uses commits missing from main for the button", async () => {
    let current = status({ changed: 0, unpushed: 1, ahead: 0, behind: 1 });
    const { event } = open({ workspace: WORKTREE, status: () => current });
    const user = userEvent.setup();
    await user.click(await pushButton());
    const dialog = await pushDialog();
    expect(dialog.getByText(WORKTREE.branch)).toBeTruthy();
    expect(dialog.getByText("origin/main")).toBeTruthy();
    expect(dialog.getByText(/Rebase .*origin\/main and push directly to main/)).toBeTruthy();
    expect(dialog.queryByText(/will be refused/)).toBeNull();
    expect(confirm().disabled).toBe(false);
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    current = status({ changed: 0, published: false, ahead: undefined, unpushed: 0 });
    act(() => event("workspace.pushed", { branch: "main", pushed: true }));
    await waitFor(() => expect(screen.getByTestId("push-button").textContent).toBe("Pushed"));
  });

  it("pushes, says so meanwhile, and reads the status again", async () => {
    let current = status();
    let pending: Received | null = null;
    const { server } = open({
      status: () => current,
      handle: (req) => {
        if (req.method !== "workspace/push") return undefined;
        pending = req;
        return SILENT;
      },
    });
    const user = userEvent.setup();
    await user.click(await pushButton());
    // Nothing is pushed by the button itself: the dialog asks first.
    await pushDialog();
    expect(server.requests("workspace/push")).toHaveLength(0);
    expect(confirm().textContent).toBe("Commit and push");
    await user.click(confirm());
    await waitFor(() => expect(pending).not.toBeNull());
    expect(screen.getByTestId("push-button").textContent).toBe("Pushing…");
    expect(confirm().textContent).toBe("Pushing…");
    expect(confirm().disabled).toBe(true);
    expect(server.requests("workspace/push")[0]?.params).toMatchObject({
      session_id: "ses_0001",
      message: "chore: review",
    });
    current = status({ changed: 0 });
    act(() =>
      server.send({
        jsonrpc: "2.0",
        id: (pending as unknown as Received).id,
        result: { branch: "agentcode/review", commit: "a".repeat(40), pushed: true },
      }),
    );
    await waitFor(() => expect(screen.getByTestId("push-button").textContent).toBe("Pushed"));
    expect(server.requests("workspace/status").length).toBeGreaterThanOrEqual(2);
    // It worked: the dialog is gone.
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows a failed push with the server's detail until dismissed", async () => {
    const { server } = open({
      handle: (req) => {
        if (req.method !== "workspace/push") return undefined;
        throw {
          code: ERROR_CODES.invalid_state,
          message: "git push failed",
          data: { detail: "remote: Permission denied" },
        };
      },
    });
    const user = userEvent.setup();
    await user.click(await pushButton());
    const dialog = await pushDialog();
    await user.click(confirm());
    // The dialog stays, with the reason, and what it lists is read again.
    const said = "Push failed: git push failed: remote: Permission denied";
    expect((await screen.findByTestId("push-dialog-error")).textContent).toBe(said);
    await waitFor(() => expect(detailRequests(server)).toHaveLength(2));
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    // The reason stays under the button.
    expect(screen.getByTestId("push-error").textContent).toBe(said);
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByTestId("push-error")).toBeNull();
  });

  it("shows a failed automatic push from the session's events, until the next push", async () => {
    const { server, event } = open({
      handle: (req) =>
        req.method === "workspace/push" ? { branch: "agentcode/review", pushed: true } : undefined,
    });
    await pushButton();
    act(() =>
      event("workspace.pushed", {
        branch: "agentcode/review",
        pushed: false,
        automatic: true,
        error: "The remote has commits this branch lacks.",
      }),
    );
    expect((await screen.findByTestId("push-error")).textContent).toBe(
      "Automatic push failed: The remote has commits this branch lacks.",
    );
    await waitFor(() => expect(server.requests("workspace/status")).toHaveLength(2));
    const user = userEvent.setup();
    await user.click(screen.getByTestId("push-button"));
    const dialog = await pushDialog();
    // It was not a failure of this dialog's: it is not repeated in it.
    expect(dialog.queryByTestId("push-dialog-error")).toBeNull();
    await user.click(confirm());
    await waitFor(() => expect(screen.queryByTestId("push-error")).toBeNull());
  });

  it("is in the changes beside the conversation too", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({
      media: query,
      matches: query.startsWith("(min-width:"),
      addEventListener() {},
      removeEventListener() {},
    }));
    open({ hash: "#/s/ses_0001" });
    const pane = await screen.findByRole("complementary", { name: "Turn changes" });
    expect((await within(pane).findByTestId("push-button")).textContent).toBe(
      "Commit 3 files and push",
    );
  });

  it("follows the capabilities of the computer the session is on", async () => {
    const machine: Machine = {
      id: "mch_0001",
      name: "laptop",
      status: "connected",
      created_at: "2026-01-01T00:00:00.000Z",
      target: { ssh: { host: "laptop" } },
      capabilities: { workspace: { checkpoints: true, worktrees: false, push: true } },
    };
    const { server } = open({ push: false, machine });
    expect((await pushButton()).textContent).toBe("Commit 3 files and push");
    expect(server.requests("workspace/status").length).toBeGreaterThan(0);
  });
});

describe("commit message suggestions", () => {
  it.each([
    ["Improve Subagent Visibility", "feat: improve subagent visibility"],
    ["Add Tests For PushDialog", "test: add tests for PushDialog"],
    ["Fix missing links", "fix: fix missing links"],
    ["Document the API", "docs: document the API"],
    ["API cleanup", "chore: API cleanup"],
    ["feat(web)!: replace the editor", "feat(web)!: replace the editor"],
    ["  ", "chore: update session files"],
  ])("suggests a Conventional Commit for %j", (title, expected) => {
    expect(suggestCommitMessage(title)).toBe(expected);
  });
});

describe("the Push dialog", () => {
  it("lists the files to commit and the commits to push, and takes the message", async () => {
    const { server } = open({
      status: () => status({ changed: 3, ahead: 2 }),
      detail: () => ({ files: FILES, commits: COMMITS, unpushed: 2 }),
      handle: (req) =>
        req.method === "workspace/push"
          ? { branch: "agentcode/review", commit: "e".repeat(40), pushed: true }
          : undefined,
    });
    const user = userEvent.setup();
    await user.click(await pushButton());
    const dialog = await pushDialog();
    expect(detailRequests(server)).toHaveLength(1);
    expect(dialog.getByText("github.com/me/project")).toBeTruthy();
    expect(dialog.getByText("agentcode/review")).toBeTruthy();
    expect(dialog.getByText("origin/agentcode/review")).toBeTruthy();

    const files = within(dialog.getByRole("region", { name: "3 files to commit" }));
    expect(files.getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "Addeddocs/notes.md",
      "Modifiedsrc/main.rs",
      "Deletedsrc/old.rs",
    ]);
    const commits = within(dialog.getByRole("region", { name: "2 commits to push" }));
    const rows = commits.getAllByRole("listitem").map((li) => li.textContent ?? "");
    expect(rows).toHaveLength(2);
    expect(rows[0]).toContain("ccccccc");
    expect(rows[0]).toContain("Parse the header");
    expect(rows[0]).toContain("Ann");
    expect(rows[1]).toContain("Add the parser");

    // The suggestion is selected. Shift+Enter still adds a second line.
    const message = dialog.getByLabelText("Commit message") as HTMLTextAreaElement;
    expect(message.value).toBe("chore: review");
    await waitFor(() => expect(document.activeElement).toBe(message));
    expect([message.selectionStart, message.selectionEnd]).toEqual([0, message.value.length]);
    await user.keyboard(
      "Parse the header{Shift>}{Enter}{/Shift}{Shift>}{Enter}{/Shift}Before the body.",
    );
    expect(server.requests("workspace/push")).toHaveLength(0);
    await user.click(confirm());
    await waitFor(() => expect(server.requests("workspace/push")).toHaveLength(1));
    expect(server.requests("workspace/push")[0]?.params).toMatchObject({
      session_id: "ses_0001",
      message: "Parse the header\n\nBefore the body.",
    });
  });

  it("leaves the message to the server when it is emptied", async () => {
    const { server } = open({
      detail: () => ({ files: FILES, unpushed: 0 }),
      handle: (req) =>
        req.method === "workspace/push" ? { branch: "agentcode/review", pushed: true } : undefined,
    });
    const user = userEvent.setup();
    await user.click(await pushButton());
    const dialog = await pushDialog();
    await user.clear(dialog.getByLabelText("Commit message"));
    await user.click(confirm());
    await waitFor(() => expect(server.requests("workspace/push")).toHaveLength(1));
    expect(server.requests("workspace/push")[0]?.params).not.toHaveProperty("message");
  });

  it("asks for no message when there is nothing to commit, and the button has the focus", async () => {
    const { server } = open({
      status: () => status({ changed: 0, ahead: 2 }),
      detail: () => ({ commits: COMMITS, unpushed: 2 }),
      handle: (req) =>
        req.method === "workspace/push" ? { branch: "agentcode/review", pushed: true } : undefined,
    });
    const user = userEvent.setup();
    await user.click(await pushButton());
    const dialog = await pushDialog();
    expect(dialog.queryByLabelText("Commit message")).toBeNull();
    expect(dialog.queryByRole("region", { name: /to commit/ })).toBeNull();
    expect(dialog.getByRole("region", { name: "2 commits to push" })).toBeTruthy();
    expect(confirm().textContent).toBe("Push");
    await waitFor(() => expect(document.activeElement).toBe(confirm()));
    await user.keyboard("{Enter}");
    await waitFor(() => expect(server.requests("workspace/push")).toHaveLength(1));
    expect(server.requests("workspace/push")[0]?.params).not.toHaveProperty("message");
  });

  it("pushes nothing when it is cancelled or closed with Escape", async () => {
    const { server } = open({ detail: () => ({ files: FILES, unpushed: 0 }) });
    const user = userEvent.setup();
    await user.click(await pushButton());
    const dialog = await pushDialog();
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.click(await pushButton());
    await pushDialog();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.requests("workspace/push")).toHaveLength(0);
  });

  it("says how many more there are than it lists, and that the remote is ahead", async () => {
    open({
      status: () => status({ changed: 240, ahead: 60, behind: 1 }),
      detail: () => ({ files: FILES, commits: COMMITS, unpushed: 60 }),
    });
    await userEvent.setup().click(await pushButton());
    const dialog = await pushDialog();
    const files = within(dialog.getByRole("region", { name: "240 files to commit" }));
    expect(files.getByText("and 237 more")).toBeTruthy();
    const commits = within(dialog.getByRole("region", { name: "60 commits to push" }));
    expect(commits.getByText("and 58 more")).toBeTruthy();
    expect(
      dialog.getByText(
        "The remote has 1 commit this branch lacks. The push will be refused until they are brought in.",
      ),
    ).toBeTruthy();
  });

  it("shows the counts alone from a computer that lists nothing", async () => {
    open({ status: () => status({ changed: 2, ahead: 1 }) });
    await userEvent.setup().click(await pushButton());
    const dialog = await pushDialog();
    const files = within(dialog.getByRole("region", { name: "2 files to commit" }));
    expect(files.queryAllByRole("listitem")).toHaveLength(0);
    expect(files.queryByText(/more/)).toBeNull();
    expect(dialog.getByRole("region", { name: "1 commit to push" })).toBeTruthy();
    expect(dialog.getByLabelText("Commit message")).toBeTruthy();
    expect(confirm().disabled).toBe(false);
  });

  it("waits for a running turn", async () => {
    const { event } = open({ detail: () => ({ files: FILES, unpushed: 0 }) });
    const user = userEvent.setup();
    await user.click(await pushButton());
    const dialog = await pushDialog();
    act(() => event("turn.started", { turn: makeTurn(1, { status: "running" }) }));
    await waitFor(() => expect(confirm().disabled).toBe(true));
    expect(
      dialog.getByText("A turn is running. Wait for it to finish before pushing."),
    ).toBeTruthy();
  });
});

describe("the Push menu", () => {
  it("turns pushing after every turn on, and remembers the choice", async () => {
    const { server } = open({
      config: { model: "mock-small" },
      handle: (req) =>
        req.method === "session/set_config"
          ? { config: { auto_push: true }, effect: "immediate" }
          : undefined,
    });
    await pushButton();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "More push actions" }));
    const item = screen.getByRole("menuitemradio", { name: "Push after every turn" });
    expect(item.getAttribute("aria-checked")).toBe("false");
    expect(screen.queryByRole("menuitem", { name: "Open pull request" })).toBeNull();
    await user.click(item);
    await waitFor(() =>
      expect(server.requests("session/set_config")[0]?.params).toMatchObject({
        session_id: "ses_0001",
        key: "auto_push",
        value: true,
      }),
    );
    expect(window.localStorage.getItem("agentcode.web.autoPush")).toBe("true");
    await user.click(screen.getByRole("button", { name: "More push actions" }));
    await waitFor(() =>
      expect(
        screen
          .getByRole("menuitemradio", { name: "Push after every turn" })
          .getAttribute("aria-checked"),
      ).toBe("true"),
    );
    window.localStorage.removeItem("agentcode.web.autoPush");
  });

  it("reflects the session's setting", async () => {
    open({ config: { model: "mock-small", auto_push: true } });
    await pushButton();
    await userEvent.setup().click(screen.getByRole("button", { name: "More push actions" }));
    expect(
      screen
        .getByRole("menuitemradio", { name: "Push after every turn" })
        .getAttribute("aria-checked"),
    ).toBe("true");
  });

  it("opens the pull request outside the app", async () => {
    const opened = vi.spyOn(window, "open").mockImplementation(() => null);
    const url = "https://github.com/me/project/pull/7";
    const { server } = open({
      workspace: WORKTREE,
      status: () => status({ pull_requests: true }),
      handle: (req) =>
        req.method === "workspace/pull_request" ? { url, created: true } : undefined,
    });
    await pushButton();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "More push actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Open pull request" }));
    // The dialog asks first, with the session's title as the pull request's.
    const dialog = await pushDialog("Open pull request");
    expect(dialog.getByText("origin/agentcode/review")).toBeTruthy();
    expect(dialog.queryByText(/push directly to main/)).toBeNull();
    expect(server.requests("workspace/pull_request")).toHaveLength(0);
    const title = dialog.getByLabelText("Title") as HTMLInputElement;
    expect(title.value).toBe("Review");
    await user.clear(title);
    await user.type(title, "Add the parser");
    await user.type(dialog.getByLabelText("Description"), "Reads the header first.");
    await user.click(dialog.getByLabelText("Draft"));
    expect(confirm().textContent).toBe("Open pull request");
    await user.click(confirm());
    await waitFor(() => expect(opened).toHaveBeenCalledWith(url, "_blank", "noopener,noreferrer"));
    expect(server.requests("workspace/pull_request")[0]?.params).toMatchObject({
      session_id: "ses_0001",
      title: "Add the parser",
      body: "Reads the header first.",
      draft: true,
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByTestId("push-pull-request").textContent).toContain(url);
  });

  it("shows a failed pull request like a failed push", async () => {
    open({
      status: () => status({ pull_requests: true }),
      handle: (req) => {
        if (req.method !== "workspace/pull_request") return undefined;
        throw { code: ERROR_CODES.unsupported, message: "gh is not installed" };
      },
    });
    await pushButton();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "More push actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Open pull request" }));
    await pushDialog("Open pull request");
    await user.click(confirm());
    expect((await screen.findByTestId("push-dialog-error")).textContent).toBe(
      "Pull request failed: gh is not installed",
    );
    expect(screen.getByTestId("push-error").textContent).toBe(
      "Pull request failed: gh is not installed",
    );
  });
});

describe(":push and :pr", () => {
  it("open the dialog from any tab of the session", async () => {
    const { server } = open({
      hash: "#/s/ses_0001",
      detail: () => ({ files: FILES, unpushed: 0 }),
      handle: (req) =>
        req.method === "workspace/push"
          ? { branch: "agentcode/review", commit: "b".repeat(40), pushed: true }
          : undefined,
    });
    await screen.findByLabelText("Prompt");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard(":push{Enter}");
    const dialog = await pushDialog();
    expect(server.requests("workspace/push")).toHaveLength(0);
    // The message has the focus, the title selected: typing replaces it, Enter pushes.
    const message = dialog.getByLabelText("Commit message") as HTMLTextAreaElement;
    await waitFor(() => expect(document.activeElement).toBe(message));
    await user.keyboard("Fix the parser{Enter}");
    await waitFor(() => expect(server.requests("workspace/push")).toHaveLength(1));
    expect(server.requests("workspace/push")[0]?.params).toMatchObject({
      session_id: "ses_0001",
      message: "Fix the parser",
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("push at once with the words after :push as the message, and say how it went", async () => {
    const { server } = open({
      hash: "#/s/ses_0001",
      handle: (req) =>
        req.method === "workspace/push"
          ? { branch: "agentcode/review", commit: "b".repeat(40), pushed: true }
          : undefined,
    });
    await screen.findByLabelText("Prompt");
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard(":push Fix the parser{Enter}");
    await waitFor(() => expect(server.requests("workspace/push")).toHaveLength(1));
    expect(server.requests("workspace/push")[0]?.params).toMatchObject({
      session_id: "ses_0001",
      message: "Fix the parser",
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() =>
      expect(screen.getByTestId("key-message").textContent).toBe("Pushed agentcode/review"),
    );
  });

  it("open the pull request's dialog", async () => {
    const { server } = open({ hash: "#/s/ses_0001" });
    await screen.findByLabelText("Prompt");
    await screen.findByTestId("bottom-line");
    await userEvent.setup().keyboard(":pr{Enter}");
    const dialog = await pushDialog("Open pull request");
    expect((dialog.getByLabelText("Title") as HTMLInputElement).value).toBe("Review");
    expect(server.requests("workspace/pull_request")).toHaveLength(0);
  });

  it("say why a pull request with the title after :pr failed", async () => {
    vi.spyOn(window, "open").mockImplementation(() => null);
    open({
      hash: "#/s/ses_0001",
      handle: (req) => {
        if (req.method !== "workspace/pull_request") return undefined;
        throw { code: ERROR_CODES.invalid_state, message: "The branch is the default branch" };
      },
    });
    await screen.findByLabelText("Prompt");
    await screen.findByTestId("bottom-line");
    await userEvent.setup().keyboard(":pr Add retries{Enter}");
    await waitFor(() =>
      expect(screen.getByTestId("key-message").textContent).toBe(
        "Pull request failed: The branch is the default branch",
      ),
    );
  });

  it("are not there when the computer cannot push", async () => {
    const { server } = open({ hash: "#/s/ses_0001", push: false });
    await screen.findByLabelText("Prompt");
    await screen.findByTestId("bottom-line");
    await userEvent.setup().keyboard(":push{Enter}");
    await waitFor(() => expect(screen.getByTestId("key-message").textContent).toMatch(/push/));
    expect(server.requests("workspace/push")).toHaveLength(0);
  });
});
