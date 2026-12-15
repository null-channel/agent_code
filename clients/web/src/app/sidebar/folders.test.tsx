// Project folders in the sidebar: collapsing them and "Show all", kept in this browser per
// server and project and restored; storage holding garbage; a search over a collapsed
// project; archived projects left out of the sidebar and of the new-session dialog.

import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { boundFolds, FOLDS_KEY, MAX_ENTRIES, parseFolds } from "./folds";
import { project, summary, World } from "./test-world";

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

async function nav() {
  return sidebar().findByRole("navigation", { name: "Projects and sessions" });
}

function region(name: string) {
  return within(screen.getByTestId("sidebar")).getByRole("region", { name });
}

function twoProjects() {
  return new World(
    [project("prj_1", "webapp"), project("prj_2", "docs")],
    [
      summary("ses_1", "prj_1", "Fix the retry test", { status: "waiting" }, 1),
      summary("ses_2", "prj_1", "Add dark mode", {}, 2),
      summary("ses_3", "prj_2", "Write the guide", {}, 3),
    ],
  );
}

describe("collapsing a project", () => {
  it("shows only the name and the counts, and is restored after a reload", async () => {
    const user = userEvent.setup();
    twoProjects().render();
    await nav();
    const webapp = await waitFor(() => region("webapp"));
    await within(webapp).findByRole("link", { name: /Add dark mode/ });
    const fold = within(webapp).getByRole("button", { name: "Sessions in webapp" });
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    const list = document.getElementById(fold.getAttribute("aria-controls") ?? "");
    expect(list).not.toBeNull();

    await user.click(fold);
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    expect(within(webapp).queryByRole("link", { name: /Add dark mode/ })).toBeNull();
    expect(within(webapp).getByTestId("session-count").textContent).toBe("2 sessions");
    expect(within(webapp).getByTestId("project-waiting").textContent).toContain("1");
    // The other project is not affected.
    expect(within(region("docs")).getByRole("link", { name: /Write the guide/ })).toBeTruthy();
    const stored = JSON.parse(window.localStorage.getItem(FOLDS_KEY) ?? "{}");
    expect(stored.srv_0001.prj_1.c).toBe(1);
    expect(stored.srv_0001.prj_2).toBeUndefined();

    // A new page in this browser: the project is still collapsed.
    cleanup();
    twoProjects().render();
    const again = await waitFor(() => region("webapp"));
    await within(region("docs")).findByRole("link", { name: /Write the guide/ });
    expect(
      within(again)
        .getByRole("button", { name: "Sessions in webapp" })
        .getAttribute("aria-expanded"),
    ).toBe("false");
    expect(within(again).queryByRole("link", { name: /Add dark mode/ })).toBeNull();

    // Expanding it again leaves nothing behind.
    await user.click(within(again).getByRole("button", { name: "Sessions in webapp" }));
    expect(await within(again).findByRole("link", { name: /Add dark mode/ })).toBeTruthy();
    expect(JSON.parse(window.localStorage.getItem(FOLDS_KEY) ?? "{}")).toEqual({});
  });

  it("shows matching sessions while searching, without changing what is stored", async () => {
    const user = userEvent.setup();
    twoProjects().render();
    const webapp = await waitFor(() => region("webapp"));
    await within(webapp).findByRole("link", { name: /Add dark mode/ });
    await user.click(within(webapp).getByRole("button", { name: "Sessions in webapp" }));
    const before = window.localStorage.getItem(FOLDS_KEY);

    const search = within(screen.getByRole("banner")).getByRole("searchbox", {
      name: "Search sessions",
    });
    await user.type(search, "dark");
    const found = await waitFor(() => region("webapp"));
    expect(within(found).getByRole("link", { name: /Add dark mode/ })).toBeTruthy();
    const fold = within(found).getByRole("button", { name: "Sessions in webapp" });
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    expect((fold as HTMLButtonElement).disabled).toBe(true);
    expect(window.localStorage.getItem(FOLDS_KEY)).toBe(before);

    await user.clear(search);
    const back = await waitFor(() => region("webapp"));
    expect(within(back).queryByRole("link", { name: /Add dark mode/ })).toBeNull();
  });

  it("collapses the sessions of an unknown project too", async () => {
    const user = userEvent.setup();
    new World(
      [project("prj_1", "webapp")],
      [summary("ses_9", "prj_gone", "Lost session")],
    ).render();
    const other = await waitFor(() => region("Other sessions"));
    await within(other).findByRole("link", { name: /Lost session/ });
    await user.click(within(other).getByRole("button", { name: "Sessions in Other sessions" }));
    expect(within(other).queryByRole("link", { name: /Lost session/ })).toBeNull();
    expect(within(other).getByTestId("session-count").textContent).toBe("1 session");
    const stored = JSON.parse(window.localStorage.getItem(FOLDS_KEY) ?? "{}");
    expect(stored.srv_0001.prj_gone.c).toBe(1);
  });

  it("ignores garbage in storage", async () => {
    window.localStorage.setItem(FOLDS_KEY, "{not json");
    twoProjects().render();
    const webapp = await waitFor(() => region("webapp"));
    expect(await within(webapp).findByRole("link", { name: /Add dark mode/ })).toBeTruthy();

    cleanup();
    window.localStorage.setItem(
      FOLDS_KEY,
      JSON.stringify({ srv_0001: { prj_1: "yes", prj_2: { c: true, a: 7 } }, other: [1, 2] }),
    );
    const user = userEvent.setup();
    twoProjects().render();
    const again = await waitFor(() => region("webapp"));
    expect(await within(again).findByRole("link", { name: /Add dark mode/ })).toBeTruthy();
    expect(within(region("docs")).getByRole("link", { name: /Write the guide/ })).toBeTruthy();
    // A change writes a clean value.
    await user.click(within(again).getByRole("button", { name: "Sessions in webapp" }));
    expect(JSON.parse(window.localStorage.getItem(FOLDS_KEY) ?? "")).toEqual({
      srv_0001: { prj_1: { c: 1, t: expect.any(Number) } },
    });
  });
});

describe("Show all", () => {
  it("starts with the five most recent sessions in the sidebar and on the project page", async () => {
    const user = userEvent.setup();
    const many = Array.from({ length: 7 }, (_, i) =>
      summary(`ses_${i}`, "prj_1", `Session ${i}`, { archived: i === 6 }, i),
    );
    // The oldest conversation was just resumed.
    many[0] = summary("ses_0", "prj_1", "Session 0", { updated_at: "2026-01-02T00:00:00.000Z" });
    new World([project("prj_1", "webapp")], many).render();
    const webapp = await waitFor(() => region("webapp"));
    await user.click(within(webapp).getByRole("link", { name: /webapp/i }));
    const page = await screen.findByRole("region", { name: "Sessions" });
    for (const box of [webapp, page]) {
      const list = within(box);
      const links = () => list.getAllByRole("link", { name: /Session \d/ });
      expect(links()).toHaveLength(5);
      expect(links()[0]?.textContent).toContain("Session 0");
      expect(links()[4]?.textContent).toContain("Session 2");
      await user.click(list.getByRole("button", { name: "Show all 6" }));
      expect(links()).toHaveLength(6);
      await user.click(list.getByRole("button", { name: "Show fewer" }));
      expect(links()).toHaveLength(5);
    }
  });

  it("is kept and restored", async () => {
    const user = userEvent.setup();
    const many = Array.from({ length: 10 }, (_, i) =>
      summary(`ses_${i}`, "prj_1", `Session ${i}`, {}, i),
    );
    new World([project("prj_1", "webapp")], many).render();
    const webapp = await waitFor(() => region("webapp"));
    await within(webapp).findByRole("link", { name: /Session 9/ });
    expect(within(webapp).queryByRole("link", { name: /Session 0/ })).toBeNull();
    await user.click(within(webapp).getByRole("button", { name: "Show all 10" }));
    expect(within(webapp).getByRole("link", { name: /Session 0/ })).toBeTruthy();

    cleanup();
    new World([project("prj_1", "webapp")], many).render();
    const again = await waitFor(() => region("webapp"));
    expect(await within(again).findByRole("link", { name: /Session 0/ })).toBeTruthy();
    expect(within(again).getByRole("button", { name: "Show fewer" })).toBeTruthy();
  });
});

describe("the stored folds", () => {
  it("keep only well-formed folders", () => {
    expect(parseFolds(null)).toEqual({});
    expect(parseFolds("[]")).toEqual({});
    expect(parseFolds('"x"')).toEqual({});
    expect(
      parseFolds(JSON.stringify({ s: { a: { c: 1, t: 5 }, b: { c: 0 }, d: { a: 1, t: "x" } } })),
    ).toEqual({ s: { a: { c: 1, t: 5 }, d: { a: 1, t: 0 } } });
  });

  it("are bounded, the oldest going first", () => {
    const projects: Record<string, { c: 1; t: number }> = {};
    for (let i = 0; i < MAX_ENTRIES + 20; i++) projects[`p${i}`] = { c: 1, t: i };
    const bounded = boundFolds({ s: projects });
    const kept = Object.keys(bounded.s ?? {});
    expect(kept).toHaveLength(MAX_ENTRIES);
    expect(kept).not.toContain("p0");
    expect(kept).toContain(`p${MAX_ENTRIES + 19}`);
  });
});

describe("archived projects", () => {
  it("are left out of the sidebar with their sessions, and out of the new-session dialog", async () => {
    const user = userEvent.setup();
    const world = new World(
      [project("prj_1", "webapp"), project("prj_2", "attic", { archived: true })],
      [summary("ses_1", "prj_1", "Fix the retry test"), summary("ses_2", "prj_2", "Old work")],
    ).render();
    const n = await nav();
    await within(n).findByRole("link", { name: /Fix the retry test/ });
    expect(within(n).queryByRole("region", { name: "attic" })).toBeNull();
    expect(within(n).queryByRole("region", { name: "Other sessions" })).toBeNull();
    expect(within(n).queryByRole("link", { name: /Old work/ })).toBeNull();

    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = await screen.findByRole("dialog", { name: "New session" });
    const options = within(dialog)
      .getAllByRole("option")
      .map((o) => o.textContent);
    expect(options).toEqual(["webapp (/home/me/webapp)"]);
    await user.keyboard("{Escape}");

    // Unarchived elsewhere: it comes back.
    world.emit("project.changed", {
      project: project("prj_2", "attic"),
      removed: false,
      reason: "updated",
    });
    expect(await within(n).findByRole("region", { name: "attic" })).toBeTruthy();
    expect(within(n).getByRole("link", { name: /Old work/ })).toBeTruthy();
  });
});
