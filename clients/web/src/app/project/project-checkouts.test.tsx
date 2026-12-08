// The settings of a project with checkouts on several computers: each checkout under its
// computer's name, this computer first, with its directory, its trust and Remove. With one
// checkout the page is as it always was.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { project, summary } from "../sidebar/test-world";
import { HERE, MachineWorld, machine, REMOTE, there } from "./machine-world";

function main() {
  return within(document.querySelector("[data-main-area]") as HTMLElement);
}

function world(): MachineWorld {
  return new MachineWorld(
    [{ ...HERE, local_config: true }, there()],
    [summary("ses_here", "prj_here", "Fix here", {}, 1)],
    [machine("mch_laptop", "laptop")],
  );
}

describe("a project's settings with two checkouts", () => {
  it("shows each checkout under its computer, this one first, with its own trust", async () => {
    const w = world();
    window.location.hash = "#/p/prj_there/settings";
    w.render();
    await main().findByRole("heading", { level: 1, name: /Settings of webapp/ });
    const checkouts = await main().findAllByTestId("project-checkout");
    expect(checkouts.map((c) => c.getAttribute("aria-label"))).toEqual(["devbox", "laptop"]);
    const [here, away] = checkouts.map((c) => within(c));
    expect(here?.getByText("/home/me/webapp")).toBeTruthy();
    expect(away?.getByText("/Users/me/webapp")).toBeTruthy();
    // This computer's checkout has configuration of its own to trust; the laptop's has none.
    expect(here?.getByRole("button", { name: /Review/ })).toBeTruthy();
    expect(away?.queryByRole("button", { name: /Review/ })).toBeNull();
    expect(main().getByText(REMOTE.url)).toBeTruthy();
  });

  it("removes one checkout, and then looks as with one", async () => {
    const user = userEvent.setup();
    const w = world();
    window.location.hash = "#/p/prj_here/settings";
    w.render();
    await main().findAllByTestId("project-checkout");
    await user.click(main().getByRole("button", { name: "Remove the checkout on laptop" }));
    await waitFor(() =>
      expect(w.calls("project/remove")).toEqual([
        expect.objectContaining({ project_id: "prj_there" }),
      ]),
    );
    await waitFor(() => expect(main().queryByTestId("project-checkout")).toBeNull());
    expect(main().getByTestId("project-trust")).toBeTruthy();
    expect(main().getByText("/home/me/webapp")).toBeTruthy();
  });

  it("goes to the remaining checkout when the page's own is removed", async () => {
    const user = userEvent.setup();
    const w = world();
    w.sessions = [];
    window.location.hash = "#/p/prj_here/settings";
    w.render();
    await main().findAllByTestId("project-checkout");
    await user.click(main().getByRole("button", { name: "Remove the checkout on devbox" }));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_there/settings"));
    expect(
      await main().findByRole("heading", { level: 1, name: /Settings of webapp/ }),
    ).toBeTruthy();
  });

  it("shows why a checkout was not removed", async () => {
    const user = userEvent.setup();
    const w = world();
    w.failing.set("project/remove", { code: -32009, message: "it still has sessions" });
    // The failing map is the base world's: route project/remove through it.
    const ours = w.server.handler;
    w.server.handler = (req, s) => {
      const fail = req.method === "project/remove" ? w.failing.get(req.method) : undefined;
      if (fail !== undefined) throw fail;
      return ours(req, s);
    };
    window.location.hash = "#/p/prj_here/settings";
    w.render();
    await main().findAllByTestId("project-checkout");
    await user.click(main().getByRole("button", { name: "Remove the checkout on devbox" }));
    expect((await main().findByRole("alert")).textContent).toContain("it still has sessions");
    expect(main().getAllByTestId("project-checkout")).toHaveLength(2);
  });

  it("archives and unarchives every checkout", async () => {
    const user = userEvent.setup();
    const w = world();
    window.location.hash = "#/p/prj_here/settings";
    w.render();
    await main().findAllByTestId("project-checkout");
    await user.click(main().getByRole("button", { name: "Archive project" }));
    await waitFor(() => expect(w.calls("project/update")).toHaveLength(2));
    await user.click(await main().findByRole("button", { name: "Unarchive" }));
    await waitFor(() => expect(w.calls("project/update")).toHaveLength(4));
    expect(w.calls("project/update").map((c) => [c.project_id, c.archived])).toEqual([
      ["prj_here", true],
      ["prj_there", true],
      ["prj_here", false],
      ["prj_there", false],
    ]);
  });

  it("lists the archived sessions of every checkout", async () => {
    const w = world();
    w.sessions = [
      summary("ses_a", "prj_here", "Old here", { archived: true }, 1),
      summary("ses_b", "prj_there", "Old there", { archived: true }, 2),
    ];
    window.location.hash = "#/p/prj_here/settings";
    w.render();
    const archived = within(await main().findByRole("region", { name: "Archived sessions" }));
    await archived.findByText("Old there");
    expect(archived.getByText("Old here")).toBeTruthy();
  });
});

describe("a project's settings with one checkout", () => {
  it("has no list of checkouts and no Remove", async () => {
    const w = new MachineWorld([project("prj_1", "webapp")], [], [machine("mch_laptop", "laptop")]);
    window.location.hash = "#/p/prj_1/settings";
    w.render();
    await screen.findByTestId("project-trust");
    expect(main().queryByTestId("project-checkout")).toBeNull();
    expect(main().queryByRole("button", { name: /Remove/ })).toBeNull();
  });
});
