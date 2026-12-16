import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { project, summary, World } from "../sidebar/test-world";

async function setup() {
  const world = new World(
    [project("prj_a", "Alpha"), project("prj_b", "Beta")],
    [
      summary("ses_one", "prj_a", "First", { status: "running" }, 3),
      summary("ses_two", "prj_a", "Second", { status: "waiting" }, 2),
      summary("ses_three", "prj_b", "Third", { status: "error" }, 1),
    ],
  ).render();
  await within(screen.getByTestId("sidebar")).findByText("Third");
  await screen.findByTestId("bottom-line");
  screen.getByRole("main").focus();
  return { world, user: userEvent.setup() };
}

const preview = () => screen.queryByRole("region", { name: /^(Sessions|Needs attention)$/ });
const selected = () => preview()?.querySelector('[aria-current="true"]')?.textContent;

describe("holding g to browse sessions", () => {
  it("moves both ways in sidebar order, opening only the final selection on release", async () => {
    const { world, user } = await setup();
    await user.keyboard("{g>}j");
    expect(selected()).toContain("First");
    await user.keyboard("jj");
    expect(selected()).toContain("Third");
    await user.keyboard("k");
    expect(selected()).toContain("Second");
    expect(window.location.hash).toBe("");
    expect(world.calls("session/subscribe")).toHaveLength(0);
    await user.keyboard("{/g}");
    expect(preview()).toBeNull();
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_two"));
    await waitFor(() => expect(world.calls("session/subscribe")).toHaveLength(1));
  });

  it("wraps in priority order and leaves skipped results unread", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const { world, user } = await setup();
    const session = summary("ses_one", "prj_a", "First", { status: "idle" }, 3);
    world.sessions[0] = session;
    world.emit("session.changed", { session });
    const sidebar = within(screen.getByTestId("sidebar"));
    await sidebar.findByTitle("Finished, unread");
    await user.keyboard("{g>}l");
    expect(selected()).toContain("Third");
    await user.keyboard("l");
    expect(selected()).toContain("Second");
    await user.keyboard("l");
    expect(selected()).toContain("Finished, unread");
    await user.keyboard("l");
    expect(selected()).toContain("Third");
    await user.keyboard("hh{/g}");
    await waitFor(() => expect(window.location.hash).toBe("#/s/ses_two"));
    await screen.findByTestId("session-view");
    expect(sidebar.getByTitle("Finished, unread")).toBeTruthy();
  });

  it("ignores g auto-repeat, repeats movement, and can switch lists while held", async () => {
    await setup();
    const main = screen.getByRole("main");
    fireEvent.keyDown(main, { key: "g" });
    fireEvent.keyDown(main, { key: "g", repeat: true });
    expect(screen.getByTestId("key-pending").textContent).toBe("g");
    fireEvent.keyDown(main, { key: "j" });
    fireEvent.keyDown(main, { key: "j", repeat: true });
    expect(selected()).toContain("Second");
    fireEvent.keyUp(main, { key: "j" });
    fireEvent.keyDown(main, { key: "h" });
    expect(selected()).toContain("Third");
    fireEvent.keyUp(main, { key: "g" });
    expect(window.location.hash).toBe("#/s/ses_three");
  });

  it("cancels on Escape or loss of focus and leaves ordinary g sequences working", async () => {
    const { user } = await setup();
    await user.keyboard("{g>}k{Escape}{/g}");
    expect(preview()).toBeNull();
    await user.keyboard("{g>}h");
    expect(selected()).toContain("Second");
    fireEvent.blur(window);
    expect(preview()).toBeNull();
    await user.keyboard("{/g}");
    expect(window.location.hash).toBe("");
    await user.keyboard("gs");
    const dialog = await screen.findByRole("dialog", { name: "Sessions" });
    await user.keyboard("{g>}j{/g}");
    expect((within(dialog).getByRole("combobox") as HTMLInputElement).value).toBe("gj");
    expect(preview()).toBeNull();
  });

  it("does not open a replacement if the selected request was answered elsewhere", async () => {
    const { user, world } = await setup();
    await user.keyboard("{g>}h");
    expect(selected()).toContain("Second");
    const session = summary("ses_two", "prj_a", "Second", { status: "running" }, 4);
    world.emit("session.changed", { session });
    await screen.findByText("Session no longer in the list");
    await user.keyboard("{/g}");
    expect(preview()).toBeNull();
    expect(window.location.hash).toBe("");
  });

  it("keeps the current session when nothing needs attention and shows the keys in help", async () => {
    const { user, world } = await setup();
    for (const s of world.sessions) {
      world.emit("session.changed", { session: { ...s, status: "running" } });
    }
    await waitFor(() =>
      expect(within(screen.getByTestId("sidebar")).getAllByTitle("Running")).toHaveLength(3),
    );
    await user.keyboard("{g>}l");
    expect(preview()?.textContent).toContain("Nothing needs your attention");
    await user.keyboard("{/g}");
    expect(window.location.hash).toBe("");
    await user.keyboard("?hold g");
    const dialog = within(screen.getByRole("dialog", { name: "Keys" }));
    for (const chord of ["gj", "gk", "gh", "gl"]) expect(dialog.getByText(chord)).toBeTruthy();
  });
});
