// The directory field in the add-project dialog: when it asks, what it shows, and its keys.
// The server is a fake with a made-up tree; the pause is timed on a fake clock.

import { ERROR_CODES } from "@agentcode/protocol";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { rpcError } from "../../test/fake-server";
import {
  browsed,
  browseServer,
  fakeClock,
  fromTree,
  openAddDialog,
  project,
  realClock,
  settle,
  shownNames,
  tick,
  type User,
} from "./PathFieldTestServer";

let user: User;

beforeEach(() => {
  user = userEvent.setup();
});

/** From here on the pause is timed on a fake clock, which the user's own waits move too. */
function clock(): void {
  fakeClock();
  user = userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });
}

afterEach(() => {
  realClock();
});

function pathField(dialog: HTMLElement): HTMLInputElement {
  return within(dialog).getByRole("combobox", { name: "Path" }) as HTMLInputElement;
}

/**
 * The add-project dialog with its path field focused and the home directory asked for (on
 * the real clock: connecting needs it), then the fake clock.
 */
async function ready(server = browseServer()) {
  const dialog = await openAddDialog(user, server);
  const field = pathField(dialog);
  expect(document.activeElement).toBe(field);
  await waitFor(() => expect(server.requests("project/browse")).toHaveLength(1));
  await settle();
  clock();
  return { server, dialog, field };
}

function highlighted(field: HTMLInputElement): string | null {
  const id = field.getAttribute("aria-activedescendant");
  if (id === null) return null;
  return document.getElementById(id)?.querySelector(".font-mono")?.textContent ?? null;
}

describe("asking the server", () => {
  it("asks for the home directory as soon as the field has the focus", async () => {
    const { server, field } = await ready();
    expect(browsed(server)).toEqual(["~/"]);
    expect(shownNames()).toEqual(["agentcode/", "agents/", "code/", "docs/", "webapp/"]);
    expect(field.getAttribute("aria-expanded")).toBe("true");
    expect(field.getAttribute("aria-controls")).toBe(screen.getByRole("listbox").id);
    expect(field.getAttribute("aria-autocomplete")).toBe("list");
  });

  it("waits for a pause in typing before asking again", async () => {
    const { server, field } = await ready();
    await user.type(field, "~/co");
    await tick(100);
    expect(browsed(server)).toEqual(["~/"]);
    // Meanwhile what was listed is narrowed to what still fits.
    expect(shownNames()).toEqual(["code/"]);
    await tick(20);
    expect(browsed(server)).toEqual(["~/", "~/co"]);
  });

  it("never shows an older answer over a newer one", async () => {
    const held: { id: number; path: string }[] = [];
    const server = browseServer({
      browse: (path, req) => {
        if (path === "~/") return fromTree(path);
        held.push({ id: req.id, path });
        return undefined;
      },
    });
    const { field } = await ready(server);
    await user.type(field, "~/a");
    await tick(120);
    await user.type(field, "g");
    await tick(120);
    expect(held.map((h) => h.path)).toEqual(["~/a", "~/ag"]);
    const answer = (id: number | undefined, names: string[]) =>
      server.send({
        jsonrpc: "2.0",
        id,
        result: {
          directory: "/home/me/",
          entries: names.map((name) => ({ name, path: `/home/me/${name}`, git: false })),
          truncated: false,
        },
      });
    answer(held[1]?.id, ["agentcode"]);
    await settle();
    expect(shownNames()).toEqual(["agentcode/"]);
    answer(held[0]?.id, ["agentcode", "agile", "aging-old"]);
    await settle();
    expect(shownNames()).toEqual(["agentcode/"]);
  });

  it("marks git repositories and directories that are already projects", async () => {
    const server = browseServer({ projects: [project(1, "/home/me/webapp/")] });
    await ready(server);
    const options = screen.getAllByRole("option");
    const text = (name: string) =>
      options.find((o) => o.textContent?.startsWith(`${name}/`))?.textContent ?? "";
    expect(text("agentcode")).toBe("agentcode/git");
    expect(text("webapp")).toBe("webapp/gitalready a project");
    expect(text("docs")).toBe("docs/");
  });

  it("says when there are more than it listed", async () => {
    const server = browseServer({
      browse: () => ({
        directory: "/srv/",
        entries: [{ name: "a", path: "/srv/a", git: false }],
        truncated: true,
      }),
    });
    const { dialog } = await ready(server);
    expect(within(dialog).getByText("More directories match: keep typing.")).toBeTruthy();
    expect(server.requests("project/browse")[0]?.params.limit).toBe(200);
  });

  it("asks nothing from a read-only connection", async () => {
    const server = browseServer({ scopes: ["read"] });
    const dialog = await openAddDialog(user, server);
    clock();
    await user.type(pathField(dialog), "~/co");
    await tick(500);
    expect(browsed(server)).toEqual([]);
    expect(shownNames()).toBeNull();
  });
});

describe("what the server may answer", () => {
  it("hints at the form of a path the server cannot read", async () => {
    const server = browseServer({
      browse: (path) => {
        if (path.startsWith("~") || path.startsWith("/")) return fromTree(path);
        throw rpcError(ERROR_CODES.invalid_params, "path must be absolute");
      },
    });
    const { dialog, field } = await ready(server);
    await user.clear(field);
    await user.type(field, "code");
    await tick(120);
    expect(shownNames()).toBeNull();
    expect(within(dialog).getByText("Start with / or ~/")).toBeTruthy();
    expect(within(dialog).queryByRole("alert")).toBeNull();
    await user.clear(field);
    await user.type(field, "~/");
    await tick(120);
    expect(within(dialog).queryByText("Start with / or ~/")).toBeNull();
    expect(shownNames()?.length).toBe(5);
  });

  for (const [name, code] of [
    ["an older server", ERROR_CODES.method_not_found],
    ["a read-only connection", ERROR_CODES.forbidden],
  ] as const) {
    it(`works as a plain field, asking once, against ${name}`, async () => {
      const server = browseServer({
        browse: () => {
          throw rpcError(code, "no");
        },
      });
      const { dialog, field } = await ready(server);
      expect(browsed(server)).toEqual(["~/"]);
      await user.type(field, "/home/me/a");
      await tick(500);
      await user.tab();
      await user.click(field);
      await user.type(field, "b");
      await tick(500);
      expect(browsed(server)).toEqual(["~/"]);
      expect(shownNames()).toBeNull();
      expect(within(dialog).queryByRole("alert")).toBeNull();
      expect(within(dialog).queryByText("Start with / or ~/")).toBeNull();
      // Tab moves on as in any field.
      await user.tab();
      expect(document.activeElement).toBe(within(dialog).getByLabelText("Name"));
    });
  }

  it("shows nothing and says nothing when the server fails otherwise", async () => {
    const server = browseServer({
      browse: (path) => {
        if (path === "~/") return fromTree(path);
        throw rpcError(ERROR_CODES.internal_error, "disk on fire");
      },
    });
    const { dialog, field } = await ready(server);
    await user.type(field, "~/co");
    await tick(120);
    expect(shownNames()).toBeNull();
    expect(within(dialog).queryByRole("alert")).toBeNull();
    // It asks again for the next text.
    await user.type(field, "d");
    await tick(120);
    expect(browsed(server)).toEqual(["~/", "~/co", "~/cod"]);
  });
});

describe("keys", () => {
  it("moves through the suggestions with Down and Up, from none and back to none", async () => {
    const { field } = await ready();
    expect(highlighted(field)).toBeNull();
    await user.keyboard("{ArrowDown}");
    expect(highlighted(field)).toBe("agentcode/");
    expect(screen.getAllByRole("option")[0]?.getAttribute("aria-selected")).toBe("true");
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}");
    expect(highlighted(field)).toBe("webapp/");
    await user.keyboard("{ArrowDown}");
    expect(highlighted(field)).toBeNull();
    await user.keyboard("{ArrowUp}");
    expect(highlighted(field)).toBe("webapp/");
    await user.keyboard("{ArrowUp}{ArrowUp}{ArrowUp}{ArrowUp}{ArrowUp}");
    expect(highlighted(field)).toBeNull();
  });

  it("takes a highlighted suggestion with Enter and asks for the next level at once", async () => {
    const { server, field } = await ready();
    await user.type(field, "~/co");
    await tick(120);
    await user.keyboard("{ArrowDown}{Enter}");
    expect(field.value).toBe("~/code/");
    expect(server.requests("project/add")).toHaveLength(0);
    await tick(0);
    expect(browsed(server)).toEqual(["~/", "~/co", "~/code/"]);
    expect(shownNames()).toEqual(["alpha/", "beta/"]);
    expect(highlighted(field)).toBeNull();
  });

  it("leaves Enter to the form when nothing is highlighted", async () => {
    // jsdom does not submit a form from Enter when its button is outside it (the dialog's
    // footer), so this checks that the field lets the key through untouched. The inline
    // form, which adds on Enter itself, shows the whole path (PathField.dialogs.test.tsx).
    const { field } = await ready();
    await user.type(field, "~/code");
    await tick(120);
    expect(shownNames()).toEqual(["code/"]);
    expect(fireEvent.keyDown(field, { key: "Enter" })).toBe(true);
    expect(field.value).toBe("~/code");
  });

  it("completes with Tab as far as the suggestions agree, then moves on", async () => {
    const { dialog, field } = await ready();
    await user.type(field, "~/ag");
    await tick(120);
    expect(shownNames()).toEqual(["agentcode/", "agents/"]);
    await user.keyboard("{Tab}");
    expect(field.value).toBe("~/agent");
    expect(document.activeElement).toBe(field);
    await tick(0);
    // Nothing more in common: Tab leaves the field.
    await user.keyboard("{Tab}");
    expect(document.activeElement).toBe(within(dialog).getByLabelText("Name"));
    // Shift+Tab always goes back.
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(document.activeElement).toBe(field);
  });

  it("takes the only suggestion left with Tab, and a highlighted one", async () => {
    const { field } = await ready();
    await user.type(field, "~/do");
    await tick(120);
    await user.keyboard("{Tab}");
    expect(field.value).toBe("~/docs/");
    await user.clear(field);
    await user.type(field, "~/");
    await tick(120);
    await user.keyboard("{ArrowDown}{ArrowDown}{Tab}");
    expect(field.value).toBe("~/agents/");
  });

  it("completes with the answer when Tab comes before the pause is over", async () => {
    const { server, field } = await ready();
    await user.type(field, "~/ag{Tab}");
    await settle();
    expect(browsed(server)).toEqual(["~/", "~/ag"]);
    expect(field.value).toBe("~/agent");
    expect(document.activeElement).toBe(field);
  });

  it("lets Tab leave the field when there is nothing to complete", async () => {
    const { dialog, field } = await ready();
    await user.type(field, "~/zzz");
    await tick(120);
    expect(shownNames()).toBeNull();
    await user.keyboard("{Tab}");
    expect(document.activeElement).toBe(within(dialog).getByLabelText("Name"));
  });

  it("takes a clicked suggestion and keeps the focus", async () => {
    const { server, field } = await ready();
    await user.click(screen.getByRole("option", { name: /^code\// }));
    expect(field.value).toBe("~/code/");
    expect(document.activeElement).toBe(field);
    await tick(0);
    expect(browsed(server)).toEqual(["~/", "~/code/"]);
    expect(shownNames()).toEqual(["alpha/", "beta/"]);
  });
});
