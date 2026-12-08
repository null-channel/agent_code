// Settings > Computers: the other computers, their status, "Try again", removing one (asked
// first) and adding one; admin-only controls; a server that does not relay; `:computers`.

import type { ServerCapabilities } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { machine, project, World, type WorldOptions } from "../sidebar/test-world";
import { computerStatus } from "./computers";

const RELAYS: ServerCapabilities = {
  workspace: { checkpoints: false, worktrees: false },
  machines: true,
};

function world(options: Partial<WorldOptions> = {}): World {
  return new World([project("prj_a", "alpha")], [], {
    capabilities: RELAYS,
    machines: [
      machine("mch_a", "laptop", { target: { ssh: { host: "me@laptop.lan" } } }),
      machine("mch_b", "desk", { status: "disconnected", detail: "ssh: connection refused" }),
    ],
    ...options,
  });
}

async function open(w: World) {
  window.location.hash = "#/settings/computers";
  w.render();
  await screen.findByRole("heading", { name: "Computers" });
  return userEvent.setup();
}

function rows(): HTMLElement[] {
  return screen.queryAllByTestId("computer");
}

describe("Settings > Computers", () => {
  it("lists the computers with their host and status", async () => {
    await open(world());
    await waitFor(() => expect(rows()).toHaveLength(2));
    const [laptop, desk] = rows() as [HTMLElement, HTMLElement];
    expect(laptop.textContent).toContain("laptop");
    expect(laptop.textContent).toContain("me@laptop.lan");
    expect(within(laptop).getByTestId("computer-status").textContent).toBe("Connected");
    expect(within(desk).getByTestId("computer-status").textContent).toBe(
      "Not connected: ssh: connection refused",
    );
    expect(within(laptop).queryByRole("button", { name: "Try again" })).toBeNull();
    // The page is listed among the settings.
    const nav = screen.getByRole("navigation", { name: "Settings" });
    expect(within(nav).getByRole("link", { name: "Computers" })).toBeTruthy();
  });

  it("tries one that is not connected again", async () => {
    const w = world();
    const user = await open(w);
    await waitFor(() => expect(rows()).toHaveLength(2));
    await user.click(within(rows()[1] as HTMLElement).getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(w.calls("machine/connect")).toMatchObject([{ machine_id: "mch_b" }]),
    );
    await waitFor(() =>
      expect(within(rows()[1] as HTMLElement).getByTestId("computer-status").textContent).toBe(
        "Connecting…",
      ),
    );
  });

  it("removes one after asking", async () => {
    const w = world();
    const user = await open(w);
    await waitFor(() => expect(rows()).toHaveLength(2));
    await user.click(within(rows()[0] as HTMLElement).getByRole("button", { name: "Remove" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove this computer?" });
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(w.calls("machine/remove")).toMatchObject([{ machine_id: "mch_a" }]));
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("adds one by its SSH host, the name and program behind More", async () => {
    const w = world({ machines: [] });
    const user = await open(w);
    expect(await screen.findByText("No other computers yet.")).toBeTruthy();
    const form = screen.getByRole("form", { name: "Add a computer" });
    expect(within(form).queryByLabelText("Name")).toBeNull();
    await user.click(within(form).getByRole("button", { name: "Add computer" }));
    expect(within(form).getByRole("alert").textContent).toContain("SSH host");
    expect(w.calls("machine/add")).toEqual([]);

    await user.type(within(form).getByLabelText("SSH host"), "me@box");
    await user.click(within(form).getByRole("button", { name: "More" }));
    await user.type(within(form).getByLabelText("Name"), "box");
    await user.type(within(form).getByLabelText("Program on that computer"), "~/bin/agentcode");
    await user.click(within(form).getByRole("button", { name: "Add computer" }));
    await waitFor(() =>
      expect(w.calls("machine/add")).toMatchObject([
        { ssh: { host: "me@box", command: "~/bin/agentcode" }, name: "box" },
      ]),
    );
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(within(rows()[0] as HTMLElement).getByTestId("computer-status").textContent).toBe(
      "Connecting…",
    );
    expect((within(form).getByLabelText("SSH host") as HTMLInputElement).value).toBe("");
  });

  it("offers adding and removing only with the admin scope", async () => {
    await open(world({ scopes: ["read", "operate"] }));
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(screen.queryByRole("form", { name: "Add a computer" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("is not offered by a server that does not relay, and says so in one line", async () => {
    window.location.hash = "#/settings/computers";
    new World([project("prj_a", "alpha")], []).render();
    expect((await screen.findByTestId("settings-left-out")).textContent).toContain("Computers");
    const nav = screen.getByRole("navigation", { name: "Settings" });
    expect(within(nav).queryByRole("link", { name: "Computers" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Add computer" })).toBeNull();
  });

  it("opens from :computers", async () => {
    window.location.hash = "#/";
    world().render();
    await screen.findByTestId("bottom-line");
    screen.getByRole("main").focus();
    const user = userEvent.setup();
    await user.keyboard(":computers{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/settings/computers"));
    await screen.findByRole("heading", { name: "Computers" });
  });
});

describe("computerStatus", () => {
  it("says how a computer is doing", () => {
    expect(computerStatus({ status: "connected" })).toBe("Connected");
    expect(computerStatus({ status: "connecting" })).toBe("Connecting…");
    expect(computerStatus({ status: "disconnected" })).toBe("Not connected");
    expect(computerStatus({ status: "disconnected", detail: " gone " })).toBe(
      "Not connected: gone",
    );
  });
});
