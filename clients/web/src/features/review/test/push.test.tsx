// The Push control on a session's changes (docs/machines-and-git.md, section 7): shown only
// when the session's computer can push and the status has a remote; its label from the
// status; pushing, a failed push (asked for and automatic), "Push after every turn", "Open
// pull request", the status read again, the changes beside the conversation, and `:push`
// and `:pr`.

import type { Machine, WorkspaceStatusResult } from "@agentcode/protocol";
import { ERROR_CODES } from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Received } from "../../../test/fake-server";
import { renderApp, savedServer } from "../../../test/render";
import { resetPushState } from "../push/state";
import { makeTurn, type SessionServerOptions, sessionServer } from "./helpers";

afterEach(() => {
  resetPushState();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Returned by a test's `handle`: the request is not answered (yet). */
const SILENT = Symbol("silent");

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
  readonly handle?: (req: Received) => unknown;
  readonly hash?: string;
}

function open(options: OpenOptions = {}) {
  const { status: statusOf, handle, hash, ...rest } = options;
  const { server, session } = sessionServer({
    push: true,
    turns: [makeTurn(0)],
    ...rest,
    handle: (req) => {
      const answer = handle?.(req);
      if (answer === SILENT) return undefined;
      if (answer !== undefined) return answer;
      if (req.method === "workspace/status") return (statusOf ?? (() => status()))();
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
    await waitFor(() => expect(pending).not.toBeNull());
    expect(screen.getByTestId("push-button").textContent).toBe("Pushing…");
    expect(server.requests("workspace/push")[0]?.params).toMatchObject({ session_id: "ses_0001" });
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
  });

  it("shows a failed push with the server's detail until dismissed", async () => {
    open({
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
    const alert = await screen.findByTestId("push-error");
    expect(alert.textContent).toBe("Push failed: git push failed: remote: Permission denied");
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
    await userEvent.setup().click(screen.getByTestId("push-button"));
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
      status: () => status({ pull_requests: true }),
      handle: (req) =>
        req.method === "workspace/pull_request" ? { url, created: true } : undefined,
    });
    await pushButton();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "More push actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Open pull request" }));
    await waitFor(() => expect(opened).toHaveBeenCalledWith(url, "_blank", "noopener,noreferrer"));
    expect(server.requests("workspace/pull_request")[0]?.params).toMatchObject({
      session_id: "ses_0001",
    });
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
    expect((await screen.findByTestId("push-error")).textContent).toBe(
      "Pull request failed: gh is not installed",
    );
  });
});

describe(":push and :pr", () => {
  it("push from any tab of the session, and say how it went", async () => {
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
    await user.keyboard(":push{Enter}");
    await waitFor(() => expect(server.requests("workspace/push")).toHaveLength(1));
    await waitFor(() =>
      expect(screen.getByTestId("key-message").textContent).toBe("Pushed agentcode/review"),
    );
  });

  it("say why a pull request failed", async () => {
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
    await userEvent.setup().keyboard(":pr{Enter}");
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
