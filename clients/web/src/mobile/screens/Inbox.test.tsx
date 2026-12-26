import { emptyServerView, ServerStore } from "@agentcode/client";
import type { Project, ProjectId, SessionId, SessionSummary } from "@agentcode/protocol";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { Inbox } from "./Inbox";

const PROJECT: Project = {
  id: "prj_agentcode" as ProjectId,
  name: "agentcode",
  root: "/home/dev/agentcode",
  git: true,
  created_at: "2026-11-01T00:00:00.000Z",
};

function session(id: string, extra: Partial<SessionSummary> = {}): SessionSummary {
  return {
    id: id as SessionId,
    project_id: PROJECT.id,
    agent_id: "helper",
    title: id,
    archived: false,
    status: "idle",
    created_at: PROJECT.created_at,
    updated_at: PROJECT.created_at,
    workspace: { mode: "in_place", path: PROJECT.root },
    ...extra,
  };
}

const BUILD = session("Review the build", {
  status: "running",
  created_at: "2026-11-08T12:00:00.000Z",
  updated_at: "2026-11-09T12:00:00.000Z",
  workspace: {
    mode: "worktree",
    base_ref: "main",
    branch: "mobile-build",
    path: "/home/dev/worktrees/mobile-build",
  },
});
const TESTS = session("Add request tests", {
  status: "waiting",
  created_at: "2026-11-01T12:00:00.000Z",
  updated_at: "2026-11-13T12:00:00.000Z",
});

function serverView(sessions: readonly SessionSummary[]) {
  const store = new ServerStore();
  store.load({ projects: [PROJECT], agents: [], sessions });
  return store.getSnapshot();
}

it("shows recent activity, project context and status, and opens the chosen chat", async () => {
  const user = userEvent.setup();
  const open = vi.fn();
  render(
    <Inbox
      view={serverView([BUILD, TESTS, session("Archived chat", { archived: true })])}
      onOpen={open}
    />,
  );

  const rows = within(screen.getByRole("list", { name: "Recent chats" })).getAllByRole("button");
  expect(rows).toHaveLength(2);
  expect(rows[0]?.textContent).toContain("Add request tests");
  expect(rows[0]?.textContent).toContain("Waiting for you");
  const build = screen.getByRole("button", { name: /Review the build/ });
  expect(build.textContent).toContain("agentcode");
  expect(build.textContent).toContain("mobile-build");
  expect(build.textContent).toContain("Running");
  await user.click(build);
  expect(open).toHaveBeenCalledExactlyOnceWith(BUILD.id);
});

it("combines the status filter and search and restores the list when filters clear", async () => {
  const user = userEvent.setup();
  render(<Inbox view={serverView([BUILD, TESTS])} onOpen={vi.fn()} />);

  await user.click(screen.getByRole("button", { name: "Waiting" }));
  expect(screen.queryByRole("button", { name: /Review the build/ })).toBeNull();
  expect(screen.getByRole("button", { name: /Add request tests/ })).toBeTruthy();
  await user.type(
    screen.getByRole("searchbox", { name: "Search chats" }),
    "MOBILE-BUILD agentcode",
  );
  expect(screen.getByRole("heading", { name: "No matching chats" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Running" }));
  expect(screen.queryByRole("button", { name: /Add request tests/ })).toBeNull();
  expect(screen.getByRole("button", { name: /Review the build/ })).toBeTruthy();

  await user.click(screen.getByRole("button", { name: "Waiting" }));
  await user.click(screen.getByRole("button", { name: "Clear filters" }));
  expect(screen.getByRole("button", { name: "All chats" }).getAttribute("aria-pressed")).toBe(
    "true",
  );
  expect(screen.getByRole<HTMLInputElement>("searchbox", { name: "Search chats" }).value).toBe("");
  expect(screen.getByRole("button", { name: /Add request tests/ })).toBeTruthy();
});

it("distinguishes fetching the first list from a connected server with no chats", () => {
  const open = vi.fn();
  const { rerender } = render(<Inbox view={emptyServerView()} onOpen={open} />);

  expect(screen.getByRole("status").textContent).toBe("Loading chats…");
  rerender(<Inbox view={serverView([])} onOpen={open} />);
  expect(screen.getByRole("heading", { name: "No chats yet" })).toBeTruthy();
});
