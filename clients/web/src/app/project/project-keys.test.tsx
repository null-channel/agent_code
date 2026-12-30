// A project's pages with the Vim keys (docs/keyboard.md 3.6): the prompt box is the view's
// prompt and its sessions are rows; a session starts from the keyboard alone (`i`, type,
// Enter); the settings page's controls are rows.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, summary, World } from "../sidebar/test-world";

const active = () => document.activeElement as HTMLElement;
const activeRow = () => active().getAttribute("data-keys-row");

function world(): World {
  return new World(
    [project("prj_a", "alpha"), project("prj_c", "gamma", { local_config: true, trusted: true })],
    [
      summary("ses_1", "prj_a", "Fix the retry test", {}, 1),
      summary("ses_2", "prj_a", "Add dark mode", {}, 2),
    ],
  );
}

describe("a project's page", () => {
  it("leaves the prompt for its sessions, opens one with Enter, and starts one with i", async () => {
    window.location.hash = "#/p/prj_a";
    const w = world().render();
    const box = await screen.findByRole("textbox", { name: "New session" });
    await screen.findByTestId("bottom-line");
    await waitFor(() => expect(active()).toBe(box));
    const user = userEvent.setup();
    // Esc leaves the box for the sessions, which are rows (the first Esc is the box's own
    // NORMAL mode, as in Vim).
    await user.keyboard("{Escape}{Escape}");
    const sessions = screen.getByRole("region", { name: "Sessions" });
    await waitFor(() => expect(sessions.contains(active())).toBe(true));
    const first = activeRow();
    await user.keyboard("j");
    expect(activeRow()).not.toBe(first);
    await user.keyboard("k");
    expect(activeRow()).toBe(first);
    // i goes back to the prompt; type and Enter start a session there.
    await user.keyboard("i");
    expect(active()).toBe(box);
    await user.keyboard("Rename the flag{Enter}");
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_a", agent_id: "helper" }),
    );
    await waitFor(() => expect(window.location.hash).toMatch(/^#\/s\/ses_new/));
  });

  it("Enter on a session row opens it", async () => {
    window.location.hash = "#/p/prj_a";
    world().render();
    await screen.findByRole("textbox", { name: "New session" });
    await screen.findByTestId("bottom-line");
    const user = userEvent.setup();
    await user.keyboard("{Escape}{Escape}");
    await user.keyboard("gg{Enter}");
    await waitFor(() => expect(window.location.hash).toMatch(/^#\/s\/ses_/));
  });

  it("is a Vim editor: edited in its NORMAL mode, started with Enter there", async () => {
    window.location.hash = "#/p/prj_a";
    const w = world().render();
    const box = await screen.findByRole("textbox", { name: "New session" });
    await screen.findByTestId("bottom-line");
    await waitFor(() => expect(active()).toBe(box));
    const user = userEvent.setup();
    await user.keyboard("Rename the old flag{Escape}bbdw");
    expect(screen.getByTestId("key-mode").textContent).toBe("NORMAL");
    // An empty box starts nothing; this one starts with what was left.
    await user.keyboard("{Enter}");
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    await waitFor(() => expect(window.location.hash).toMatch(/^#\/s\/ses_new/));
    // The session's box sends what the project's page queued: the edited text.
    await waitFor(() =>
      expect(w.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "Rename the flag" }]),
    );
  });
});

describe("a project's settings", () => {
  it("are rows: Space on Revoke trust asks, with Cancel focused", async () => {
    window.location.hash = "#/p/prj_c/settings";
    const w = world();
    const base = w.server.handler;
    w.server.handler = (req, server) =>
      req.method === "project/sandbox/get"
        ? {
            revision: "1",
            active: null,
            saved: null,
            profiles: ["default"],
            builtin_default: true,
            vault_endpoints: [],
            restart_required: false,
          }
        : base(req, server);
    w.render();
    await screen.findByLabelText("nono profile");
    await screen.findByTestId("bottom-line");
    screen.getByRole("main").focus();
    const user = userEvent.setup();
    await user.keyboard("j");
    expect(activeRow()).toBe("start");
    for (const row of ["reload", "profile", "endpoints", "save-sandbox", "secrets", "orgs"]) {
      await user.keyboard("j");
      expect(activeRow()).toBe(`prj_c:${row}`);
    }
    await user.keyboard("j");
    expect(activeRow()).toBe("revoke-trust");
    await user.keyboard(" ");
    const dialog = await screen.findByRole("dialog", { name: "Revoke trust" });
    expect(active()).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.keyboard("{Escape}");
    await user.keyboard("j");
    expect(activeRow()).toBe("archive");
  });
});
