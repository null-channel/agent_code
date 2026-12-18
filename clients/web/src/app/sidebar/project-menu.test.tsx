// A project heading's menu and dragging: "Move up" and "Move down" (the request, the order
// shown while the server's events arrive, the focus after), drag and drop, "Archive project"
// (the request, the focus after), and failures, an older server's included.

import { ERROR_CODES } from "@agentcode/protocol";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { OLDER_SERVER } from "../../common/hooks/action";
import { project, summary, World } from "./test-world";

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

/** The project headings shown, in order. */
function shownOrder(): string[] {
  const nav = sidebar().getByRole("navigation", { name: "Projects and sessions" });
  return Array.from(nav.querySelectorAll<HTMLElement>("[data-project-section]")).map(
    (s) => s.getAttribute("aria-label") ?? "",
  );
}

function menuButton(name: string): HTMLElement {
  return sidebar().getByRole("button", { name: `More actions for ${name}` });
}

function three(): World {
  return new World(
    [project("prj_a", "alpha"), project("prj_b", "beta"), project("prj_c", "gamma")],
    [summary("ses_1", "prj_a", "One"), summary("ses_2", "prj_c", "Three")],
  ).render();
}

async function ready() {
  await sidebar().findByRole("region", { name: "gamma" });
  await sidebar().findByRole("link", { name: /Three/ });
}

describe("a project's bar", () => {
  const bar = (name: string) =>
    within(sidebar().getByRole("region", { name })).getByTestId("project-heading");

  it("opens the project's page from a click anywhere on it, and is marked while it shows", async () => {
    const user = userEvent.setup();
    three();
    await ready();
    const beta = bar("beta");
    const link = within(beta).getByRole("link", { name: "beta" });
    expect(link.getAttribute("aria-current")).toBeNull();
    // On the bar itself, not on the name.
    await user.click(beta);
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_b"));
    expect(link.getAttribute("aria-current")).toBe("page");
    expect(beta.className).toContain("bg-raised");
    expect(within(bar("alpha")).getByRole("link").getAttribute("aria-current")).toBeNull();
    // On what sits in the bar beside the name: the count's place, the folder's picture.
    const heading = within(bar("gamma")).getByRole("heading", { name: /gamma/ });
    await user.click(heading);
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_c"));
    // The name still opens it, once.
    await user.click(within(bar("alpha")).getByRole("link", { name: "alpha" }));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_a"));
  });

  it("leaves the fold control and the menu their own clicks", async () => {
    const user = userEvent.setup();
    three();
    await ready();
    const before = window.location.hash;
    await user.click(sidebar().getByRole("button", { name: "Sessions in gamma" }));
    expect(sidebar().queryByRole("link", { name: /Three/ })).toBeNull();
    expect(window.location.hash).toBe(before);
    await user.click(menuButton("gamma"));
    expect(sidebar().getByRole("menu")).toBeTruthy();
    expect(window.location.hash).toBe(before);
    await user.keyboard("{Escape}");
    // A click with a modifier is the browser's (a new tab, a selection), not the bar's.
    await user.keyboard("{Control>}");
    await user.click(bar("gamma"));
    await user.keyboard("{/Control}");
    expect(window.location.hash).toBe(before);
  });

  it("accents the folder and keeps the larger project name in the normal text color", async () => {
    three();
    await ready();
    const heading = within(bar("alpha")).getByRole("heading", { name: /alpha/ });
    const title = sidebar().getByRole("link", { name: /One/ });
    // The sizes themselves are measured in a browser (clients/desktop/e2e/sidebar.ts).
    expect(heading.classList.contains("text-base")).toBe(true);
    expect(heading.classList.contains("text-fg")).toBe(true);
    expect(heading.querySelector("svg")?.classList.contains("text-accent")).toBe(true);
    expect(title.className).toContain("text-sm");
  });
});

describe("moving a project", () => {
  it("sends the new order, shows it, and keeps the focus on the project's menu", async () => {
    const user = userEvent.setup();
    const world = three();
    await ready();
    expect(shownOrder()).toEqual(["alpha", "beta", "gamma"]);

    await user.click(menuButton("gamma"));
    const menu = sidebar().getByRole("menu");
    expect(
      (within(menu).getByRole("menuitem", { name: "Move down" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    await user.click(within(menu).getByRole("menuitem", { name: "Move up" }));
    await waitFor(() => expect(world.calls("project/reorder")).toHaveLength(1));
    expect(world.calls("project/reorder")[0]?.project_ids).toEqual(["prj_a", "prj_c", "prj_b"]);
    await waitFor(() => expect(shownOrder()).toEqual(["alpha", "gamma", "beta"]));
    expect(document.activeElement).toBe(menuButton("gamma"));

    // Again: to the top, where "Move up" is disabled.
    await user.click(menuButton("gamma"));
    await user.click(sidebar().getByRole("menuitem", { name: "Move up" }));
    await waitFor(() => expect(shownOrder()).toEqual(["gamma", "alpha", "beta"]));
    expect(world.calls("project/reorder")[1]?.project_ids).toEqual(["prj_c", "prj_a", "prj_b"]);
    expect(document.activeElement).toBe(menuButton("gamma"));
    await user.click(menuButton("gamma"));
    expect(
      (sidebar().getByRole("menuitem", { name: "Move up" }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("does not jump while the server's events arrive before its answer", async () => {
    const user = userEvent.setup();
    const world = three();
    await ready();
    world.holding.add("project/reorder");
    await user.click(menuButton("alpha"));
    await user.click(sidebar().getByRole("menuitem", { name: "Move down" }));
    await waitFor(() => expect(world.calls("project/reorder")).toHaveLength(1));
    // The events (one per project) have arrived; the answer has not.
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(shownOrder()).toEqual(["beta", "alpha", "gamma"]);
    // Another client's reorder event in between moves nothing either.
    world.emit("project.changed", {
      project: { ...project("prj_c", "gamma"), position: -1 },
      removed: false,
      reason: "reordered",
    });
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(shownOrder()).toEqual(["beta", "alpha", "gamma"]);
    world.release();
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(shownOrder()).toEqual(["beta", "alpha", "gamma"]);
  });

  it("puts the order back and says why when the server refuses", async () => {
    const user = userEvent.setup();
    const world = three();
    await ready();
    world.failing.set("project/reorder", { code: ERROR_CODES.invalid_params, message: "no" });
    await user.click(menuButton("beta"));
    await user.click(sidebar().getByRole("menuitem", { name: "Move up" }));
    const beta = sidebar().getByRole("region", { name: "beta" });
    expect((await within(beta).findByRole("alert")).textContent).toContain("no");
    expect(shownOrder()).toEqual(["alpha", "beta", "gamma"]);
    // The menu still works.
    await user.click(menuButton("beta"));
    expect(
      (sidebar().getByRole("menuitem", { name: "Move up" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("says the server is too old when it does not know the method", async () => {
    const user = userEvent.setup();
    const world = three();
    await ready();
    world.failing.set("project/reorder", {
      code: ERROR_CODES.method_not_found,
      message: "unknown method project/reorder",
    });
    world.failing.set("project/update", {
      code: ERROR_CODES.method_not_found,
      message: "unknown method project/update",
    });
    await user.click(menuButton("beta"));
    await user.click(sidebar().getByRole("menuitem", { name: "Move down" }));
    const beta = sidebar().getByRole("region", { name: "beta" });
    expect((await within(beta).findByRole("alert")).textContent).toContain(OLDER_SERVER);
    await user.click(within(beta).getByRole("button", { name: "Dismiss" }));
    expect(within(beta).queryByRole("alert")).toBeNull();

    await user.click(menuButton("beta"));
    await user.click(sidebar().getByRole("menuitem", { name: "Archive project" }));
    expect((await within(beta).findByRole("alert")).textContent).toContain(OLDER_SERVER);
    expect(within(beta).getByRole("alert").textContent).not.toContain("unknown method");
    expect(sidebar().getByRole("region", { name: "beta" })).toBeTruthy();
  });
});

describe("dragging a heading", () => {
  function heading(name: string): HTMLElement {
    const section = sidebar().getByRole("region", { name });
    return section.querySelector<HTMLElement>("[draggable]") as HTMLElement;
  }

  it("moves the project to where it is dropped, with a marker meanwhile", async () => {
    const world = three();
    await ready();
    const gamma = sidebar().getByRole("region", { name: "gamma" });
    fireEvent.dragStart(heading("alpha"));
    // Over the lower half of gamma (jsdom's boxes are empty: anything at or below the middle).
    fireEvent.dragOver(gamma, { clientY: 10 });
    expect(within(gamma).getByTestId("drop-marker")).toBeTruthy();
    fireEvent.drop(gamma, { clientY: 10 });
    fireEvent.dragEnd(heading("alpha"));
    await waitFor(() => expect(world.calls("project/reorder")).toHaveLength(1));
    expect(world.calls("project/reorder")[0]?.project_ids).toEqual(["prj_b", "prj_c", "prj_a"]);
    await waitFor(() => expect(shownOrder()).toEqual(["beta", "gamma", "alpha"]));
    expect(screen.queryByTestId("drop-marker")).toBeNull();
  });

  it("does nothing when dropped where it was", async () => {
    const world = three();
    await ready();
    const alpha = sidebar().getByRole("region", { name: "alpha" });
    const beta = sidebar().getByRole("region", { name: "beta" });
    fireEvent.dragStart(heading("beta"));
    // Below alpha is just above beta: the same place, so no marker.
    fireEvent.dragOver(alpha, { clientY: 10 });
    expect(screen.queryByTestId("drop-marker")).toBeNull();
    fireEvent.dragOver(beta, { clientY: 10 });
    expect(screen.queryByTestId("drop-marker")).toBeNull();
    fireEvent.drop(beta, { clientY: 10 });
    fireEvent.dragEnd(heading("beta"));
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(world.calls("project/reorder")).toHaveLength(0);
    expect(shownOrder()).toEqual(["alpha", "beta", "gamma"]);
  });
});

describe("archiving a project", () => {
  it("sends project/update, removes it with its sessions, and focuses the next heading", async () => {
    const user = userEvent.setup();
    const world = three();
    await ready();
    await user.click(menuButton("alpha"));
    await user.click(sidebar().getByRole("menuitem", { name: "Archive project" }));
    await waitFor(() => expect(world.calls("project/update")).toHaveLength(1));
    expect(world.calls("project/update")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_a", archived: true }),
    );
    await waitFor(() => expect(shownOrder()).toEqual(["beta", "gamma"]));
    expect(sidebar().queryByRole("link", { name: /One/ })).toBeNull();
    await waitFor(() =>
      expect(document.activeElement).toBe(
        sidebar().getByRole("button", { name: "Sessions in beta" }),
      ),
    );
  });

  it("focuses the heading before it when it was the last one", async () => {
    const user = userEvent.setup();
    three();
    await ready();
    await user.click(menuButton("gamma"));
    await user.click(sidebar().getByRole("menuitem", { name: "Archive project" }));
    await waitFor(() => expect(shownOrder()).toEqual(["alpha", "beta"]));
    await waitFor(() =>
      expect(document.activeElement).toBe(
        sidebar().getByRole("button", { name: "Sessions in beta" }),
      ),
    );
  });

  it("focuses the main area when no project is left", async () => {
    const user = userEvent.setup();
    new World([project("prj_a", "alpha")], []).render();
    await sidebar().findByRole("region", { name: "alpha" });
    await user.click(menuButton("alpha"));
    await user.click(sidebar().getByRole("menuitem", { name: "Archive project" }));
    await waitFor(() => expect(sidebar().queryByRole("region", { name: "alpha" })).toBeNull());
    await waitFor(() =>
      expect(document.activeElement).toBe(document.querySelector("[data-main-area]")),
    );
  });

  it("shows the server's message next to the heading when it fails", async () => {
    const user = userEvent.setup();
    const world = three();
    await ready();
    world.failing.set("project/update", { code: ERROR_CODES.internal_error, message: "disk full" });
    await user.click(menuButton("beta"));
    await user.click(sidebar().getByRole("menuitem", { name: "Archive project" }));
    const beta = sidebar().getByRole("region", { name: "beta" });
    expect((await within(beta).findByRole("alert")).textContent).toContain("disk full");
    expect(document.activeElement).toBe(menuButton("beta"));
    await user.click(menuButton("beta"));
    expect(
      (sidebar().getByRole("menuitem", { name: "Archive project" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("offers only the project's settings without the operate scope", async () => {
    const user = userEvent.setup();
    new World([project("prj_a", "alpha")], [], { scopes: ["read"] }).render();
    await sidebar().findByRole("region", { name: "alpha" });
    await user.click(sidebar().getByRole("button", { name: "More actions for alpha" }));
    const items = within(screen.getByRole("menu")).getAllByRole("menuitem");
    expect(items.map((i) => i.textContent)).toEqual(["Project settings"]);
    expect(
      sidebar().getByRole("region", { name: "alpha" }).querySelector("[draggable]"),
    ).toBeNull();
  });

  it("opens the project's settings from the menu", async () => {
    const user = userEvent.setup();
    new World([project("prj_a", "alpha")], []).render();
    await sidebar().findByRole("region", { name: "alpha" });
    await user.click(sidebar().getByRole("button", { name: "More actions for alpha" }));
    await user.click(screen.getByRole("menuitem", { name: "Project settings" }));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_a/settings"));
    expect(await screen.findByRole("heading", { name: /Settings of alpha/ })).toBeTruthy();
  });
});
