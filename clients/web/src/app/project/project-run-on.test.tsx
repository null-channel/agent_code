// A project's page is its repository's: the checkouts on every computer are one project,
// with all their sessions, and "Run on" picks the computer a new session starts on. A
// computer without a checkout gets one first (a clone), then the session starts there.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { boxText } from "../../common/editor/testing";
import { hintLabels, hintTargets } from "../../keys/hint";
import { AGENT, project, summary } from "../sidebar/test-world";
import { HERE, MachineWorld, machine, REMOTE, there } from "./machine-world";

function main() {
  return within(document.querySelector("[data-main-area]") as HTMLElement);
}

function runOn(): HTMLSelectElement {
  return main().getByLabelText("Run on") as HTMLSelectElement;
}

function optionTexts(select: HTMLSelectElement): string[] {
  return Array.from(select.options).map((o) => o.textContent ?? "");
}

async function open(w: MachineWorld, hash: string): Promise<void> {
  window.location.hash = hash;
  w.render();
  await main().findByRole("heading", { level: 1, name: /webapp/ });
}

describe("a repository with checkouts on two computers", () => {
  function world(): MachineWorld {
    return new MachineWorld(
      [HERE, there()],
      [
        summary("ses_here", "prj_here", "Fix here", {}, 1),
        summary("ses_there", "prj_there", "Fix there", {}, 2),
      ],
      [machine("mch_laptop", "laptop")],
    );
  }

  it("shows one project with every checkout's sessions, whichever checkout's id opens it", async () => {
    const w = world();
    await open(w, "#/p/prj_there");
    const sessions = within(main().getByRole("region", { name: "Sessions" }));
    await sessions.findByRole("link", { name: /Fix here/ });
    expect(sessions.getByRole("link", { name: /Fix there/ })).toBeTruthy();
    expect(main().getByText(REMOTE.url)).toBeTruthy();
    // Both computers have a checkout; the newest session ran on the laptop.
    await waitFor(() => expect(optionTexts(runOn())).toEqual(["devbox", "laptop"]));
    expect(runOn().value).toBe("mch_laptop");
  });

  it("starts in the chosen computer's checkout, with that checkout's agents", async () => {
    const user = userEvent.setup();
    const w = world();
    await open(w, "#/p/prj_here");
    await waitFor(() => expect(runOn().value).toBe("mch_laptop"));
    await user.selectOptions(runOn(), "");
    await waitFor(() =>
      expect(w.calls("agent/list").some((c) => c.project_id === "prj_here")).toBe(true),
    );
    await user.type(main().getByRole("textbox", { name: "New session" }), "Go{Enter}");
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_here", agent_id: "helper" }),
    );
    // Push after every turn was not chosen in this browser.
    expect(w.calls("session/create")[0]).not.toHaveProperty("config");
  });

  it("defaults to a new worktree and lets the user start in place", async () => {
    const user = userEvent.setup();
    const w = world();
    await open(w, "#/p/prj_there");
    const worktree = await main().findByLabelText("New git worktree");
    expect(worktree).toHaveProperty("checked", true);
    await user.click(worktree);
    await user.click(main().getByRole("button", { name: "Start session" }));
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).not.toHaveProperty("workspace");
  });

  it("archives every checkout", async () => {
    const user = userEvent.setup();
    const w = world();
    await open(w, "#/p/prj_here");
    await user.click(main().getByRole("button", { name: "More actions for webapp" }));
    await user.click(screen.getByRole("menuitem", { name: "Archive project" }));
    await waitFor(() => expect(w.calls("project/update")).toHaveLength(2));
    expect(w.calls("project/update").map((c) => [c.project_id, c.archived])).toEqual([
      ["prj_here", true],
      ["prj_there", true],
    ]);
    expect(await main().findByText(/This project is archived/)).toBeTruthy();
    await user.click(main().getByRole("button", { name: "Unarchive" }));
    await waitFor(() => expect(w.calls("project/update")).toHaveLength(4));
    expect(
      w
        .calls("project/update")
        .slice(2)
        .map((c) => c.archived),
    ).toEqual([false, false]);
  });

  it("is reached by hint mode with the Vim keys on", async () => {
    window.localStorage.setItem("agentcode.web.keys.enabled", "on");
    const user = userEvent.setup();
    const w = world();
    await open(w, "#/p/prj_here");
    await screen.findByTestId("bottom-line");
    await waitFor(() => expect(runOn().value).toBe("mch_laptop"));
    await user.keyboard("{Escape}{Escape}f");
    const targets = hintTargets(document);
    const label = hintLabels(targets.length)[targets.indexOf(runOn())];
    expect(label).toBeDefined();
    await user.keyboard(label ?? "");
    expect(document.activeElement).toBe(runOn());
    await user.selectOptions(runOn(), "");
    expect(runOn().value).toBe("");
  });
});

describe("a computer without a checkout", () => {
  function world(options: { push?: boolean } = {}): MachineWorld {
    const w = new MachineWorld(
      [HERE],
      [summary("ses_here", "prj_here", "Fix here", {}, 1)],
      [machine("mch_laptop", "laptop")],
      options,
    );
    w.agents = [AGENT, { ...AGENT, id: "other", name: "Other" }];
    w.machineAgents.set("mch_laptop", [
      { ...AGENT, id: "other", name: "Other" },
      { ...AGENT, id: "third", name: "Third" },
    ]);
    return w;
  }

  it("is marked, lists its own agents, and keeps the agent it also has", async () => {
    const user = userEvent.setup();
    const w = world();
    await open(w, "#/p/prj_here");
    await waitFor(() => expect(optionTexts(runOn())).toEqual(["devbox", "laptop (will clone)"]));
    expect(runOn().value).toBe("");
    const agent = main().getByLabelText("Agent") as HTMLSelectElement;
    await user.selectOptions(agent, "other");
    await user.selectOptions(runOn(), "mch_laptop");
    await waitFor(() =>
      expect(w.calls("agent/list").some((c) => c.machine_id === "mch_laptop")).toBe(true),
    );
    const agents = () => main().getByLabelText("Agent") as HTMLSelectElement;
    await waitFor(() =>
      expect(Array.from(agents().options).map((o) => o.value)).toEqual(["other", "third"]),
    );
    expect(agents().value).toBe("other");
  });

  it("clones there first, saying so, then starts the session in the clone", async () => {
    window.localStorage.setItem("agentcode.web.autoPush", "true");
    const user = userEvent.setup();
    const w = world();
    w.holdClone = true;
    await open(w, "#/p/prj_here");
    await waitFor(() => expect(optionTexts(runOn())).toHaveLength(2));
    await user.selectOptions(runOn(), "mch_laptop");
    await user.type(main().getByRole("textbox", { name: "New session" }), "Go{Enter}");
    expect(await main().findByRole("button", { name: "Cloning to laptop…" })).toBeTruthy();
    expect(main().getByText("Go", { selector: "p" })).toBeTruthy();
    expect(main().queryByRole("textbox", { name: "New session" })).toBeNull();
    expect(w.calls("project/create")).toEqual([
      expect.objectContaining({ url: REMOTE.url, machine_id: "mch_laptop" }),
    ]);
    expect(w.calls("session/create")).toHaveLength(0);
    w.finishClone();
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).toEqual(
      expect.objectContaining({
        project_id: "prj_clone1",
        config: { auto_push: true },
        workspace: { mode: "worktree" },
      }),
    );
    await waitFor(() => expect(window.location.hash).toMatch(/^#\/s\/ses_new/));
    await waitFor(() =>
      expect(w.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "Go" }]),
    );
  });

  it("does not ask to push after every turn where the computer cannot push", async () => {
    window.localStorage.setItem("agentcode.web.autoPush", "true");
    const user = userEvent.setup();
    const w = world({ push: false });
    await open(w, "#/p/prj_here");
    await user.click(main().getByRole("button", { name: "Start session" }));
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).not.toHaveProperty("config");
  });

  it("shows why a clone failed, with what git said, and keeps the prompt", async () => {
    const user = userEvent.setup();
    const w = world();
    w.cloneError = {
      code: -32006,
      message: "git clone failed",
      data: { detail: "fatal: repository not found" },
    };
    await open(w, "#/p/prj_here");
    await waitFor(() => expect(optionTexts(runOn())).toHaveLength(2));
    await user.selectOptions(runOn(), "mch_laptop");
    const box = main().getByRole("textbox", { name: "New session" });
    await user.type(box, "Go{Enter}");
    const alert = await main().findByRole("alert");
    expect(alert.textContent).toContain("git clone failed");
    expect(alert.textContent).toContain("fatal: repository not found");
    expect(boxText(box)).toBe("Go");
    expect(w.calls("session/create")).toHaveLength(0);
    await user.clear(box);
  });

  it("says the computer is not connected when it went away", async () => {
    const user = userEvent.setup();
    const w = world();
    w.cloneError = { code: -32008, message: "machine unavailable", data: { machine_id: "x" } };
    await open(w, "#/p/prj_here");
    await waitFor(() => expect(optionTexts(runOn())).toHaveLength(2));
    await user.selectOptions(runOn(), "mch_laptop");
    await user.click(main().getByRole("button", { name: "Start session" }));
    expect((await main().findByRole("alert")).textContent).toBe("laptop is not connected.");
  });
});

describe("with no machines", () => {
  it("shows no Run on", async () => {
    const w = new MachineWorld([project("prj_1", "webapp")], [], []);
    await open(w, "#/p/prj_1");
    await main().findByLabelText("Agent");
    expect(main().queryByTestId("run-on")).toBeNull();
  });

  it("hides a machine that is not connected", async () => {
    const w = new MachineWorld(
      [HERE],
      [],
      [machine("mch_laptop", "laptop", { status: "disconnected" })],
    );
    await open(w, "#/p/prj_here");
    await main().findByLabelText("Agent");
    expect(main().queryByTestId("run-on")).toBeNull();
  });
});
