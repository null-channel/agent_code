// The new-session dialog offers a repository once, whatever its checkouts, and "Run on"
// beside the model picks the computer: its checkout there, or a clone first.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { HERE, MachineWorld, machine, REMOTE, there } from "../project/machine-world";
import { project, summary } from "./test-world";

async function openDialog(user: ReturnType<typeof userEvent.setup>, w: MachineWorld) {
  w.render();
  const sidebar = within(screen.getByTestId("sidebar"));
  await waitFor(() => expect(w.calls("machine/list").length).toBeGreaterThan(0));
  await user.click(await sidebar.findByRole("button", { name: "New session" }));
  return within(await screen.findByRole("dialog", { name: "New session" }));
}

function options(select: HTMLElement): string[] {
  return Array.from((select as HTMLSelectElement).options).map((o) => o.textContent ?? "");
}

describe("the new-session dialog with machines", () => {
  it("lists a repository once and starts in the checkout on the computer chosen", async () => {
    const user = userEvent.setup();
    const w = new MachineWorld(
      [HERE, project("prj_other", "other"), there()],
      [summary("ses_here", "prj_here", "Fix here", {}, 1)],
      [machine("mch_laptop", "laptop"), machine("mch_tower", "tower")],
    );
    const dialog = await openDialog(user, w);
    const select = await dialog.findByLabelText("Project");
    await waitFor(() =>
      expect(options(select)).toEqual(["other (/home/me/other)", `webapp (${REMOTE.url})`]),
    );
    // A project without a remote runs where it is: nothing to choose.
    expect(dialog.queryByLabelText("Run on")).toBeNull();
    await user.selectOptions(select, "prj_here");
    const runOn = await dialog.findByLabelText("Run on");
    expect(options(runOn)).toEqual(["devbox", "laptop", "tower (will clone)"]);
    expect((runOn as HTMLSelectElement).value).toBe("");
    await user.selectOptions(runOn, "mch_laptop");
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_there", agent_id: "helper" }),
    );
    expect(w.calls("project/create")).toHaveLength(0);
  });

  it("clones to a computer without a checkout first", async () => {
    const user = userEvent.setup();
    const w = new MachineWorld([HERE], [], [machine("mch_laptop", "laptop")]);
    w.holdClone = true;
    const dialog = await openDialog(user, w);
    const runOn = await dialog.findByLabelText("Run on");
    await user.selectOptions(runOn, "mch_laptop");
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    expect(await dialog.findByRole("button", { name: "Cloning to laptop…" })).toBeTruthy();
    w.finishClone();
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_clone1" }),
    );
    await waitFor(() => expect(window.location.hash).toMatch(/^#\/s\/ses_new/));
  });

  it("shows no Run on for a project without a remote", async () => {
    const user = userEvent.setup();
    const w = new MachineWorld([project("prj_1", "notes")], [], [machine("mch_laptop", "laptop")]);
    const dialog = await openDialog(user, w);
    await dialog.findByLabelText("Project");
    await dialog.findByRole("radio", { name: /Helper/ });
    expect(dialog.queryByLabelText("Run on")).toBeNull();
  });
});
