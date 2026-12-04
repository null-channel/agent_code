// Test kit for the directory field: a fake server with a made-up directory tree (nothing real
// is ever listed), and the two dialogs that hold the field.

import type {
  AgentInfo,
  Capabilities,
  DirectoryEntry,
  Project,
  ProjectId,
  Scope,
} from "@agentcode/protocol";
import { act, screen, waitFor, within } from "@testing-library/react";
import type userEvent from "@testing-library/user-event";
import { expect, vi } from "vitest";
import { FakeServer, INIT_RESULT, type Received } from "../../test/fake-server";
import { renderApp, savedServer } from "../../test/render";
import { fits, splitPath } from "./PathFieldText";

export type User = ReturnType<typeof userEvent.setup>;

function dir(name: string, git = false, parent = "/home/me"): DirectoryEntry {
  return { name, path: `${parent}/${name}`, git };
}

/** A made-up home directory: `~/` and `~/code/`. */
export const TREE: Readonly<Record<string, readonly DirectoryEntry[]>> = {
  "~/": [dir("agentcode", true), dir("agents"), dir("code"), dir("docs"), dir("webapp", true)],
  "~/code/": [dir("alpha", true, "/home/me/code"), dir("beta", false, "/home/me/code")],
};

/** Answers from `TREE` by the server's matching rules. */
export function fromTree(path: string): unknown {
  const { dir: d, name } = splitPath(path);
  const entries = (TREE[d] ?? []).filter((e) => fits(e.name, name));
  return { directory: d.replace(/^~\//, "/home/me/"), entries, truncated: false };
}

const CAPS: Capabilities = {
  commands: [],
  config: [],
  cost: "none",
  fork: false,
  images: false,
  mcp_passthrough: false,
  permission_modes: ["ask"],
  plan: false,
  questions: false,
  rate_limits: false,
  reasoning: "none",
  resume: false,
  rewind: "none",
  steer: false,
  subagents: false,
  system_prompt: "none",
  usage: "none",
};

const HELPER: AgentInfo = {
  id: "helper",
  name: "Helper",
  driver: "x",
  availability: "available",
  capabilities: CAPS,
  config: [],
  models: [],
};

export function project(n: number, root: string): Project {
  return {
    id: `prj_000${n}` as ProjectId,
    name: root.split("/").filter(Boolean).pop() ?? root,
    root,
    git: false,
    created_at: "2026-01-01T00:00:00.000Z",
  };
}

export interface BrowseServerOptions {
  readonly projects?: Project[];
  readonly scopes?: Scope[];
  /** Answers `project/browse`: a result, a thrown `{code, message}`, or undefined (silent). */
  readonly browse?: (path: string, req: Received) => unknown;
}

export function browseServer(options: BrowseServerOptions = {}): FakeServer {
  const projects = options.projects ?? [];
  const browse = options.browse ?? fromTree;
  const server = new FakeServer();
  if (options.scopes !== undefined) {
    const scopes = options.scopes;
    server.handshake = () => ({ ...INIT_RESULT, scopes });
  }
  server.handler = (req) => {
    switch (req.method) {
      case "project/list":
        return { projects };
      case "agent/list":
        return { agents: [HELPER] };
      case "session/list":
        return { items: [] };
      case "project/add":
        return { project: project(9, String(req.params.root)) };
      case "project/browse":
        return browse(String(req.params.path), req);
      default:
        return {};
    }
  };
  return server;
}

/** Every `path` asked of `project/browse`, in order. */
export function browsed(server: FakeServer): string[] {
  return server.requests("project/browse").map((r) => String(r.params.path));
}

/** Lets the in-memory transport and React finish what is under way. */
export async function settle(): Promise<void> {
  await act(async () => {
    for (let i = 0; i < 30; i += 1) await Promise.resolve();
  });
}

/** Moves the (fake) clock on, then settles. */
export async function tick(ms: number): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
  await settle();
}

/**
 * Fake timeouts for the pause. Testing Library waits for a timeout of 0 after every user
 * action and inside `waitFor`; it moves a fake clock only when it finds Jest's, so the part
 * it uses is lent to it until `realClock`.
 */
export function fakeClock(): void {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  Object.assign(globalThis, {
    jest: { advanceTimersByTime: (ms: number) => vi.advanceTimersByTime(ms) },
  });
}

export function realClock(): void {
  vi.useRealTimers();
  Reflect.deleteProperty(globalThis, "jest");
}

async function connected(server: FakeServer): Promise<ReturnType<typeof within>> {
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer("act_good")] });
  await waitFor(() => expect(server.requests("agent/list").length).toBeGreaterThan(0));
  return within(screen.getByTestId("sidebar"));
}

/** Opens the add-project dialog; its path field has the focus. */
export async function openAddDialog(user: User, server: FakeServer): Promise<HTMLElement> {
  const sidebar = await connected(server);
  await user.click(await sidebar.findByRole("button", { name: "Add project" }));
  return screen.findByRole("dialog", { name: "Add a project" });
}

/** Opens the new-session dialog (with no project yet, so its inline form shows). */
export async function openNewSession(user: User, server: FakeServer): Promise<HTMLElement> {
  const sidebar = await connected(server);
  await user.click(await sidebar.findByRole("button", { name: "New session" }));
  return screen.findByRole("dialog", { name: "New session" });
}

/** The suggestions' names as shown, or null when no list is shown. */
export function shownNames(): string[] | null {
  const list = screen.queryByRole("listbox");
  if (list === null) return null;
  return within(list)
    .getAllByRole("option")
    .map((o) => o.querySelector(".font-mono")?.textContent ?? "");
}
