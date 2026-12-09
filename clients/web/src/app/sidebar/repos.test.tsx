// The bar by repository: checkouts of one repository on several computers are one project,
// with the sessions of all of them, newest first; a session on another computer names it
// ("Codex on laptop"), and an open session says its computer once there are others. A
// session whose computer is not connected is dimmed and, opened, says so in one line until
// it is back. Moving and archiving act on every checkout.

import type { ProjectRemote } from "@agentcode/protocol";
import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { machine, project, summary, World } from "./test-world";

const REMOTE: ProjectRemote = { url: "git@github.com:me/app.git", key: "github.com/me/app" };

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

function shownOrder(): string[] {
  const nav = sidebar().getByRole("navigation", { name: "Projects and sessions" });
  return Array.from(nav.querySelectorAll<HTMLElement>("[data-project-section]")).map(
    (s) => s.getAttribute("aria-label") ?? "",
  );
}

function world(): World {
  return new World(
    [
      project("prj_l", "app", { remote: REMOTE, position: 0 }),
      project("prj_x", "solo", { position: 1 }),
      project("prj_r", "app", { remote: REMOTE, machine_id: "mch_a" as never, position: 2 }),
      project("prj_d", "app", { remote: REMOTE, machine_id: "mch_b" as never, position: 3 }),
    ],
    [
      summary("ses_1", "prj_l", "Local", {}, 1),
      summary("ses_2", "prj_r", "Laptop work", {}, 5),
      summary("ses_3", "prj_d", "Desk work", {}, 3),
      summary("ses_4", "prj_x", "Solo work", {}, 2),
    ],
    {
      capabilities: { workspace: { checkpoints: false, worktrees: false }, machines: true },
      machines: [
        machine("mch_a", "laptop"),
        machine("mch_b", "desk", { status: "disconnected", detail: "ssh: refused" }),
      ],
    },
  );
}

async function ready(w: World): Promise<World> {
  w.render();
  await sidebar().findByRole("link", { name: /Desk work/ });
  return w;
}

describe("the bar by repository", () => {
  it("shows one bar per repository with every checkout's sessions, newest first", async () => {
    await ready(world());
    expect(shownOrder()).toEqual(["app", "solo"]);
    const app = within(sidebar().getByRole("region", { name: "app" }));
    const titles = app
      .getAllByRole("link")
      .filter((a) => a.hasAttribute("data-session-id"))
      .map((a) => a.getAttribute("data-session-id"));
    expect(titles).toEqual(["ses_2", "ses_3", "ses_1"]);
    // A session on another computer names it; one on this computer names none.
    const computerOf = (name: RegExp) =>
      within(app.getByRole("link", { name })).queryByTestId("session-computer")?.textContent ??
      null;
    expect(computerOf(/Laptop work/)).toBe(" on laptop");
    expect(computerOf(/Desk work/)).toBe(" on desk");
    expect(computerOf(/Local/)).toBeNull();
    expect(app.getByRole("link", { name: /Laptop work/ }).textContent).toContain(
      "Helper on laptop · ",
    );
    // The session on the computer that is not connected is dimmed; the others are not.
    const desk = app.getByRole("link", { name: /Desk work/ });
    expect(desk.hasAttribute("data-unreachable")).toBe(true);
    expect(desk.className).toContain("opacity-50");
    expect(app.getByRole("link", { name: /Laptop work/ }).hasAttribute("data-unreachable")).toBe(
      false,
    );
  });

  it("opens the primary checkout's page and is marked for any checkout's session", async () => {
    const user = userEvent.setup();
    await ready(world());
    const bar = within(sidebar().getByRole("region", { name: "app" })).getByTestId(
      "project-heading",
    );
    await user.click(bar);
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_l"));
    expect(bar.classList.contains("bg-raised")).toBe(true);
    await user.click(sidebar().getByRole("link", { name: /Solo work/ }));
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_4"));
    expect(bar.classList.contains("bg-raised")).toBe(false);
    await user.click(sidebar().getByRole("link", { name: /Laptop work/ }));
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_2"));
    expect(bar.classList.contains("bg-raised")).toBe(true);
  });

  it("moves a repository with all its checkouts", async () => {
    const user = userEvent.setup();
    const w = await ready(world());
    await user.click(sidebar().getByRole("button", { name: "More actions for app" }));
    await user.click(screen.getByRole("menuitem", { name: "Move down" }));
    await waitFor(() => expect(w.calls("project/reorder")).toHaveLength(1));
    expect(w.calls("project/reorder")[0]?.project_ids).toEqual([
      "prj_x",
      "prj_l",
      "prj_r",
      "prj_d",
    ]);
    await waitFor(() => expect(shownOrder()).toEqual(["solo", "app"]));
  });

  it("archives every checkout", async () => {
    const user = userEvent.setup();
    const w = await ready(world());
    await user.click(sidebar().getByRole("button", { name: "More actions for app" }));
    await user.click(screen.getByRole("menuitem", { name: "Archive project" }));
    await waitFor(() => expect(w.calls("project/update")).toHaveLength(3));
    expect(w.calls("project/update").map((c) => c.project_id)).toEqual(["prj_l", "prj_r", "prj_d"]);
    await waitFor(() => expect(shownOrder()).toEqual(["solo"]));
  });

  it("is one bar per project against a server without machines", async () => {
    const w = new World(
      [project("prj_a", "alpha", { remote: REMOTE }), project("prj_b", "beta")],
      [summary("ses_1", "prj_a", "One")],
    );
    w.render();
    await sidebar().findByRole("link", { name: /One/ });
    expect(shownOrder()).toEqual(["alpha", "beta"]);
    expect(w.calls("machine/list")).toEqual([]);
  });
});

describe("an open session", () => {
  function computer(): string | null {
    return (
      within(screen.getByTestId("session-view")).queryByTestId("session-computer")?.textContent ??
      null
    );
  }

  it("says which computer it is on once the server has other computers", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/s/ses_2";
    await ready(world());
    await screen.findByRole("heading", { name: "Laptop work" });
    expect(computer()).toBe(" · on laptop");
    // One on this computer says this computer's name.
    await user.click(sidebar().getByRole("link", { name: /Local/ }));
    await screen.findByRole("heading", { name: "Local" });
    await waitFor(() => expect(computer()).toBe(" · on devbox"));
  });

  it("says nothing about computers on a server without others", async () => {
    const w = new World([project("prj_a", "alpha")], [summary("ses_1", "prj_a", "One")]);
    window.location.hash = "#/s/ses_1";
    w.render();
    await screen.findByRole("heading", { name: "One" });
    expect(computer()).toBeNull();
    expect(
      within(sidebar().getByRole("link", { name: /One/ })).queryByTestId("session-computer"),
    ).toBeNull();
  });
});

describe("a session whose computer is not connected", () => {
  it("says so in one line, and shows the session when the computer is back", async () => {
    const w = world();
    w.failing.set("session/subscribe", {
      code: ERROR_CODES.unavailable,
      message: "desk is not connected",
      data: { machine_id: "mch_b" },
    });
    window.location.hash = "#/s/ses_3";
    await ready(w);
    const line = await screen.findByTestId("session-unreachable");
    expect(line.textContent).toBe("desk is not connected.");
    expect(screen.queryByText("Loading session…")).toBeNull();

    w.failing.delete("session/subscribe");
    const back = machine("mch_b", "desk");
    const held = w.machines;
    w.machines = held.map((m) => (m.id === back.id ? back : m));
    w.emit("machine.changed", { machine: back, removed: false });
    await screen.findByRole("heading", { name: "Desk work" });
    expect(screen.queryByTestId("session-unreachable")).toBeNull();
    await waitFor(() =>
      expect(
        sidebar()
          .getByRole("link", { name: /Desk work/ })
          .hasAttribute("data-unreachable"),
      ).toBe(false),
    );
  });
});
