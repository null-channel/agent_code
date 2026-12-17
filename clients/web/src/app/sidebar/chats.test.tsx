import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { QUESTIONS } from "../../common/questions";
import { project, summary, World } from "./test-world";

const sidebar = () => within(screen.getByTestId("sidebar"));
const bar = (name: string) => sidebar().getByRole("button", { name });
const folder = (name: string) => within(sidebar().getByRole("region", { name }));

function world() {
  const w = new World(
    [project("prj_code", "Code")],
    [
      summary("ses_tool", "prj_code", "Fix the tests"),
      summary("ses_chat", QUESTIONS, "Which telescope?"),
    ],
  );
  const base = w.server.handler;
  w.server.handler = (req, s) => {
    if (req.method === "usage/summary")
      return { groups: [], total: { key: "", turns: 13, usage: {} } };
    if (req.method !== "session/create") return base(req, s);
    const { session } = base(req, s) as { session: object };
    return { session: { ...session, workspace: { mode: "questions" } } };
  };
  return w.render();
}

describe("sidebar bars", () => {
  const order = () =>
    sidebar()
      .getAllByRole("button", { name: /^(Projects|Chats|Usage|Settings)$/ })
      .map((b) => b.textContent);
  const expected = ["Projects", "Chats", "Usage", "Settings"];

  it("keeps Projects above Chats when toggling either section and restoring both", async () => {
    const user = userEvent.setup();
    world();
    await sidebar().findByText("Fix the tests");
    for (const name of ["Chats", "Projects", "Projects", "Chats", "Chats"]) {
      await user.click(bar(name));
      expect(order()).toEqual(expected);
      expect(document.activeElement).toBe(bar(name));
    }
    cleanup();
    world();
    await sidebar().findByText("Which telescope?");
    expect(sidebar().getByText("Fix the tests")).toBeTruthy();
    expect(order()).toEqual(expected);
  });

  it("keeps the list with its bar until collapse finishes and supports reversing mid-slide", async () => {
    const user = userEvent.setup();
    world();
    await sidebar().findByText("Fix the tests");
    const chats = bar("Chats");
    const panel = document.getElementById(chats.getAttribute("aria-controls") ?? "");
    if (!panel) throw new Error("Missing Chats panel");

    // jsdom has no CSS transition clock. Hold each collapse until we finish it.
    let finish: () => void = () => {};
    Object.defineProperty(panel, "getAnimations", {
      value: () => [
        {
          finished: new Promise<void>((resolve) => {
            finish = resolve;
          }),
        },
      ],
    });
    await user.click(chats);
    const list = sidebar().getByRole("navigation", { name: "Text-only chats" });
    expect(panel.contains(list)).toBe(true);
    await user.click(chats);
    expect(list.isConnected).toBe(true);
    expect(panel.hasAttribute("inert")).toBe(true);
    expect(sidebar().queryByRole("navigation", { name: "Text-only chats" })).toBeNull();

    await user.click(chats);
    await act(async () => finish());
    expect(sidebar().getByRole("navigation", { name: "Text-only chats" })).toBe(list);
    expect(panel.hasAttribute("inert")).toBe(false);
    await user.click(chats);
    await act(async () => finish());
    expect(list.isConnected).toBe(false);
  });

  it("keeps each heading above its list, closes the oldest of two and restores the layout", async () => {
    const user = userEvent.setup();
    const w = world();
    await sidebar().findByText("Fix the tests");
    expect(sidebar().queryByText("Which telescope?")).toBeNull();
    expect(bar("Projects").getAttribute("aria-expanded")).toBe("true");
    expect(w.calls("usage/summary")).toEqual([]);
    await user.click(bar("Chats"));
    expect(folder("Ungrouped").getByText("Which telescope?")).toBeTruthy();
    expect(sidebar().getByText("Fix the tests")).toBeTruthy();
    expect(order()).toEqual(expected);
    const body = document.getElementById(bar("Chats").getAttribute("aria-controls") ?? "");
    expect(
      (body?.compareDocumentPosition(bar("Chats")) ?? 0) & Node.DOCUMENT_POSITION_PRECEDING,
    ).toBeTruthy();
    await user.click(bar("Usage"));
    expect(await sidebar().findByText(/13 turns/)).toBeTruthy();
    expect(w.calls("usage/summary")).toHaveLength(1);
    expect(order()).toEqual(expected);
    expect(bar("Projects").getAttribute("aria-expanded")).toBe("false");
    expect(sidebar().queryByText("Fix the tests")).toBeNull();
    await user.click(bar("Settings"));
    expect(bar("Chats").getAttribute("aria-expanded")).toBe("false");
    expect(sidebar().queryByText("Which telescope?")).toBeNull();
    expect(sidebar().getByText(/13 turns/)).toBeTruthy();
    expect(sidebar().getByRole("link", { name: "Appearance" })).toBeTruthy();
    cleanup();
    world();
    await sidebar().findByText(/13 turns/);
    expect(order()).toEqual(expected);
    expect(bar("Settings").getAttribute("aria-expanded")).toBe("true");
    await user.click(bar("Settings"));
    expect(sidebar().queryByRole("link", { name: "Appearance" })).toBeNull();
    await user.click(bar("Usage"));
    expect(sidebar().queryByText(/13 turns/)).toBeNull();
    await user.click(bar("Projects"));
    expect(sidebar().getByText("Fix the tests")).toBeTruthy();
  });

  it("creates, renames, searches and removes chat projects without affecting the workspace", async () => {
    const user = userEvent.setup();
    const w = world();
    await sidebar().findByText("Fix the tests");
    await user.click(bar("Chats"));
    await user.click(bar("Add chat project"));
    await user.type(screen.getByLabelText("Project name"), "Stars{Enter}");
    await user.click(bar("More actions for Which telescope?"));
    await user.click(sidebar().getByRole("menuitem", { name: "Move to chat project…" }));
    const dialog = within(screen.getByRole("dialog", { name: "Move chat" }));
    await user.selectOptions(dialog.getByLabelText("Chat project"), "Stars");
    await user.click(dialog.getByRole("button", { name: "Move" }));
    expect(folder("Stars").getByText("Which telescope?")).toBeTruthy();
    expect(sidebar().queryByText("Ungrouped")).toBeNull();
    await user.click(bar("More actions for Stars"));
    await user.click(sidebar().getByRole("menuitem", { name: "Rename project…" }));
    const name = screen.getByLabelText("Project name");
    await user.clear(name);
    await user.type(name, "Astronomy{Enter}");
    expect(folder("Astronomy").getByText("Which telescope?")).toBeTruthy();
    expect(w.calls("project/add")).toEqual([]);
    expect(w.calls("session/update")).toEqual([]);
    await user.click(bar("Chats"));
    cleanup();
    const next = world();
    await sidebar().findByText("Fix the tests");
    const search = screen.getByRole("searchbox", { name: "Search sessions" });
    await user.type(search, "astron");
    expect(folder("Astronomy").getByText("Which telescope?")).toBeTruthy();
    expect(order()).toEqual(expected);
    expect(sidebar().queryByText("Fix the tests")).toBeNull();
    await user.clear(search);
    expect(bar("Chats").getAttribute("aria-expanded")).toBe("false");
    await user.click(bar("Chats"));
    await user.click(bar("More actions for Astronomy"));
    await user.click(sidebar().getByRole("menuitem", { name: "Remove project…" }));
    await user.click(screen.getByRole("button", { name: "Remove" }));
    expect(folder("Ungrouped").getByText("Which telescope?")).toBeTruthy();
    expect(next.calls("session/delete")).toEqual([]);
    expect(next.calls("project/remove")).toEqual([]);
  });

  it("starts a text-only conversation inside a folder and keeps the draft when switching folders", async () => {
    const user = userEvent.setup();
    const w = world();
    await sidebar().findByText("Fix the tests");
    await user.click(bar("Chats"));
    await user.click(bar("Add chat project"));
    await user.type(screen.getByLabelText("Project name"), "Travel{Enter}");
    await user.click(folder("Travel").getByText("Start a chat"));
    const select = await screen.findByLabelText("Chat project");
    expect((select as HTMLSelectElement).selectedOptions[0]?.text).toBe("Travel");
    const question = screen.getByLabelText("Your question");
    await user.type(question, "Where to go?");
    await user.selectOptions(select, "Ungrouped");
    await user.selectOptions(select, "Travel");
    await user.click(screen.getByRole("button", { name: "Ask" }));
    await waitFor(() => expect(w.calls("turn/start")).toHaveLength(1));
    expect(w.calls("session/create")[0]).toMatchObject({
      project_id: QUESTIONS,
      workspace: { mode: "questions" },
    });
    expect(w.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "Where to go?" }]);
    expect(folder("Travel").getByText("Untitled session")).toBeTruthy();
    expect(w.calls("project/add")).toEqual([]);
    expect(w.calls("fs/list")).toEqual([]);
  });
});
