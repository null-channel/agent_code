import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderApp, savedServer } from "../../test/render";
import { project, summary, World } from "../sidebar/test-world";

const button = (name: string) => screen.getByRole("button", { name });
const heading = (name: string) => screen.findByRole("heading", { name });

describe("page history", () => {
  it("toggles Workflows and the previous page without adding entries, then walks back", async () => {
    const user = userEvent.setup();
    new World([project("prj_a", "alpha")], [summary("ses_a", "prj_a", "First task")]).render();
    const sidebar = within(screen.getByTestId("sidebar"));
    expect(sidebar.queryByText("Workflows")).toBeNull();
    await user.click(await sidebar.findByRole("link", { name: /First task/ }));
    await heading("First task");
    await user.click(sidebar.getByRole("link", { name: "Settings" }));
    await heading("Connection");
    await user.click(button("Main menu"));
    await user.click(screen.getByRole("menuitem", { name: "Workflows" }));
    await heading("Workflows");
    const count = window.history.length;
    await user.keyboard("{Control>}6{/Control}");
    await heading("Connection");
    await user.keyboard("{Control>}6{/Control}");
    await heading("Workflows");
    expect(window.history.length).toBe(count);
    await user.keyboard("{Control>}o{/Control}");
    await heading("Connection");
    await user.keyboard("{Control>}o{/Control}");
    await heading("First task");
    await user.keyboard("{Control>}6{/Control}");
    await heading("Connection");
    await user.click(button("Back"));
    await heading("First task");
  });

  it("returns home from a direct Workflows link, even with Vim keys disabled", async () => {
    window.localStorage.setItem("agentcode.web.keys.enabled", "off");
    window.history.replaceState(null, "", "#/workflows");
    new World([], []).render();
    await heading("Workflows");
    await userEvent.setup().click(button("Back"));
    await heading("agentcode");
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  });

  it("starts a fresh history after switching computers", async () => {
    const user = userEvent.setup();
    const world = new World([], []);
    const { services } = renderApp({
      saved: [savedServer(), { id: "remote", name: "Remote", url: "ssh://remote" }],
      connectorFor: world.server.connectorFor,
    });
    await user.click(within(screen.getByTestId("sidebar")).getByRole("link", { name: "Settings" }));
    await heading("Connection");
    expect(button("Back")).toBeTruthy();
    await user.keyboard("]m");
    await waitFor(() => expect(services.servers.getSnapshot().currentId).toBe("remote"));
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
    await user.keyboard("{Control>}o6{/Control}");
    expect(screen.getByTestId("key-message").textContent).toBe("No previous page");
    expect(window.location.hash).toBe("#/settings");
  });
});
