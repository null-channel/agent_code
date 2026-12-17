// A project's page starts a session in the project: a prompt and Enter create the session
// and send the prompt as its first turn; the agent is the one the project last used; what
// can be set about the project is behind its menu.

import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { boxDisabled, boxText } from "../../common/editor/testing";
import { AGENT, project, summary, World } from "../sidebar/test-world";

function main() {
  return within(document.querySelector("[data-main-area]") as HTMLElement);
}

function box(): HTMLElement {
  return main().getByRole("textbox", { name: "New session" }) as HTMLElement;
}

interface Options {
  readonly archived?: boolean;
  readonly scopes?: ("read" | "operate" | "admin")[];
  readonly setup?: (w: World) => void;
}

async function open(options: Options = {}): Promise<World> {
  window.location.hash = "#/p/prj_1";
  const w = new World(
    [
      project("prj_1", "webapp", options.archived === true ? { archived: true } : {}),
      project("prj_2", "other"),
    ],
    [summary("ses_1", "prj_1", "Earlier work", {}, 1)],
    options.scopes !== undefined ? { scopes: options.scopes } : {},
  );
  options.setup?.(w);
  w.render();
  await main().findByRole("heading", { level: 1, name: /webapp/ });
  return w;
}

describe("a project's page", () => {
  it("keeps the first prompt visible while opening the session and starting the turn", async () => {
    const user = userEvent.setup();
    const w = await open();
    const answer = w.server.handler;
    w.server.handler = (req, server) => {
      if (req.method === "session/subscribe" || req.method === "turn/start") return undefined;
      return answer(req, server);
    };
    await user.click(box());
    await user.keyboard("Fix the login test{Enter}");
    await main().findByText("Opening session…");
    expect(main().getByText("Fix the login test")).toBeTruthy();
    expect(w.calls("turn/start")).toHaveLength(0);
    await waitFor(() => expect(w.calls("session/subscribe")).toHaveLength(1));
    const request = w.server.requests("session/subscribe")[0];
    if (!request) throw new Error("missing subscription");
    w.server.send({ jsonrpc: "2.0", id: request.id, result: answer(request, w.server) });
    const timeline = within(await screen.findByTestId("timeline"));
    expect(await timeline.findByText("Sending…")).toBeTruthy();
    expect(timeline.getByText("Fix the login test")).toBeTruthy();
    expect(w.calls("turn/start")).toHaveLength(1);
  });

  it("starts a session with the prompt typed, on Enter", async () => {
    const user = userEvent.setup();
    const w = await open();
    // The page is for typing: the box has the focus.
    await waitFor(() => expect(document.activeElement).toBe(box()));
    await user.keyboard("Fix the login test{Enter}");
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    const created = w.calls("session/create")[0];
    expect(created).toEqual(expect.objectContaining({ project_id: "prj_1", agent_id: "helper" }));
    // The server takes the title from the prompt and does not support worktrees.
    expect(created).not.toHaveProperty("title");
    expect(created).not.toHaveProperty("workspace");
    const id = w.sessions.at(-1)?.id as string;
    await waitFor(() => expect(window.location.hash).toBe(`#/s/${id}`));
    // The session's own prompt box sends it as the first turn, once, and ends empty.
    await waitFor(() => expect(w.calls("turn/start")).toHaveLength(1));
    expect(w.calls("turn/start")[0]).toEqual(
      expect.objectContaining({
        session_id: id,
        input: [{ type: "text", text: "Fix the login test" }],
      }),
    );
    const prompt = (await screen.findByRole("combobox", { name: "Prompt" })) as HTMLElement;
    await waitFor(() => expect(boxText(prompt)).toBe(""));
    expect(w.calls("turn/start")).toHaveLength(1);
  });

  it.each(["on", "off"])("sends a pasted image alone with Vim keys %s", async (keys) => {
    window.localStorage.setItem("agentcode.web.keys.enabled", keys);
    const user = userEvent.setup();
    const w = await open({
      setup: (world) => {
        world.agents = [{ ...AGENT, capabilities: { ...AGENT.capabilities, images: true } }];
      },
    });
    const file = new File(["screenshot"], "screen.png", { type: "image/png" });
    fireEvent.paste(box(), {
      clipboardData: {
        files: [],
        items: [{ kind: "file", getAsFile: () => file }],
        getData: () => "",
      },
    });
    // Submit immediately, even while the clipboard file is being read.
    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(w.calls("turn/start").map((call) => call.input)).toEqual([
        [{ type: "image", media_type: "image/png", data: btoa("screenshot") }],
      ]),
    );
  });

  it("keeps text and images through a failed first turn, and lets the user retry", async () => {
    const user = userEvent.setup();
    const w = await open({
      setup: (world) => {
        world.agents = [{ ...AGENT, capabilities: { ...AGENT.capabilities, images: true } }];
      },
    });
    w.failing.set("turn/start", { code: -32000, message: "try again" });
    await user.type(box(), "What is in this screenshot?");
    const files = ["keep.png", "remove.png"].map(
      (name) => new File([name], name, { type: "image/png" }),
    );
    fireEvent.paste(box(), { clipboardData: { files, getData: () => "" } });
    await user.click(await main().findByRole("button", { name: "Remove remove.png" }));
    await user.click(main().getByRole("button", { name: "Start session" }));
    expect(await screen.findByText(/Not sent: .*try again/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Remove keep.png" })).toBeTruthy();
    w.failing.delete("turn/start");
    await user.click(screen.getByRole("combobox", { name: "Prompt" }));
    await user.keyboard("{Enter}");
    const input = [
      { type: "text", text: "What is in this screenshot?" },
      { type: "image", media_type: "image/png", data: btoa("keep.png") },
    ];
    await waitFor(() =>
      expect(w.calls("turn/start").map((call) => call.input)).toEqual([input, input]),
    );
  });

  it("keeps the pasted image when switching projects or choosing a text-only agent", async () => {
    const user = userEvent.setup();
    const w = await open({
      setup: (world) => {
        world.agents = [
          { ...AGENT, capabilities: { ...AGENT.capabilities, images: true } },
          {
            ...AGENT,
            id: "text",
            probe: { installed: true, models: [], config: [], capabilities: AGENT.capabilities },
          },
        ];
      },
    });
    const file = new File(["screenshot"], "screen.png", { type: "image/png" });
    fireEvent.paste(box(), { clipboardData: { files: [file], getData: () => "" } });
    window.location.hash = "#/p/prj_2";
    await main().findByRole("heading", { level: 1, name: /other/ });
    expect(main().queryByRole("list", { name: "Attachments" })).toBeNull();
    window.location.hash = "#/p/prj_1";
    await main().findByRole("button", { name: "Remove screen.png" });
    await user.selectOptions(main().getByLabelText("Agent"), "text");
    expect(main().getByRole("alert").textContent).toContain("does not accept images");
    await user.click(main().getByRole("button", { name: "Start session" }));
    expect(w.calls("session/create")).toHaveLength(0);
    await user.selectOptions(main().getByLabelText("Agent"), "helper");
    await user.click(main().getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(w.calls("turn/start")[0]?.input).toEqual([
        { type: "image", media_type: "image/png", data: btoa("screenshot") },
      ]),
    );
  });

  it("adds a line on Shift+Enter, and starts nothing from an empty box on Enter", async () => {
    const user = userEvent.setup();
    const w = await open();
    await user.click(box());
    await user.keyboard("{Enter}");
    await user.keyboard("one{Shift>}{Enter}{/Shift}two");
    expect(boxText(box())).toBe("one\ntwo");
    expect(w.calls("session/create")).toHaveLength(0);
    // What is typed is kept while the app is open: leave nothing for the next test.
    await user.clear(box());
  });

  it("opens an empty session from the button when nothing is typed", async () => {
    const user = userEvent.setup();
    const w = await open();
    expect(boxText(box())).toBe("");
    await user.click(main().getByRole("button", { name: "Start session" }));
    const id = await waitFor(() => {
      const made = w.sessions.at(-1)?.id as string;
      expect(window.location.hash).toBe(`#/s/${made}`);
      return made;
    });
    expect(id).not.toBe("ses_1");
    await screen.findByRole("combobox", { name: "Prompt" });
    expect(w.calls("turn/start")).toHaveLength(0);
  });

  it("starts on the agent the project's last session used, or the one chosen", async () => {
    const user = userEvent.setup();
    const w = await open({
      setup: (world) => {
        world.agents = [
          AGENT,
          { ...AGENT, id: "second", name: "Second" },
          { ...AGENT, id: "gone", name: "Gone", availability: "not_installed" },
        ];
        world.sessions.push(summary("ses_2", "prj_1", "Later work", { agent_id: "second" }, 5));
      },
    });
    const agent = main().getByLabelText("Agent") as HTMLSelectElement;
    await waitFor(() => expect(agent.value).toBe("second"));
    // One that cannot be started is listed, with why, and cannot be chosen.
    const gone = within(agent).getByRole("option", { name: "Gone (not installed)" });
    expect((gone as HTMLOptionElement).disabled).toBe(true);
    await user.selectOptions(agent, "helper");
    await user.click(box());
    await user.keyboard("Go{Enter}");
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_1", agent_id: "helper" }),
    );
  });

  it("says why when no agent can be started", async () => {
    await open({
      setup: (world) => {
        world.agents = [
          {
            ...AGENT,
            availability: "not_installed",
            probe: { message: "Install it with `npm install -g helper`." },
          } as typeof AGENT,
        ];
      },
    });
    expect(await main().findByTestId("no-usable-agent")).toBeTruthy();
    expect(main().getByText(/npm install -g helper/)).toBeTruthy();
    expect(
      (main().getByRole("button", { name: "Start session" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(main().queryByLabelText("Agent")).toBeNull();
  });

  it("keeps the prompt and says why when the session cannot be started", async () => {
    const user = userEvent.setup();
    const w = await open();
    w.failing.set("session/create", { code: -32000, message: "the agent did not start" });
    await user.click(box());
    await user.keyboard("Try this{Enter}");
    expect((await main().findByRole("alert")).textContent).toContain("the agent did not start");
    expect(boxText(box())).toBe("Try this");
    expect(window.location.hash).toBe("#/p/prj_1");
    // Once it works, the same prompt goes.
    w.failing.delete("session/create");
    await user.click(main().getByRole("button", { name: "Start session" }));
    await waitFor(() => expect(w.calls("turn/start")).toHaveLength(1));
    expect(w.calls("turn/start")[0]?.input).toEqual([{ type: "text", text: "Try this" }]);
  });

  it("leaves a first prompt that could not be sent in the session's box, with the error", async () => {
    const user = userEvent.setup();
    const w = await open();
    w.failing.set("turn/start", { code: -32000, message: "the agent is not signed in" });
    await user.click(box());
    await user.keyboard("Do the thing{Enter}");
    const prompt = (await screen.findByRole("combobox", { name: "Prompt" })) as HTMLElement;
    expect(await screen.findByText(/Not sent: .*the agent is not signed in/)).toBeTruthy();
    expect(boxText(prompt)).toBe("Do the thing");
  });

  it("keeps what was typed while the app is open", async () => {
    const user = userEvent.setup();
    await open();
    await user.click(box());
    await user.keyboard("half a thought");
    window.location.hash = "#/p/prj_2";
    await main().findByRole("heading", { level: 1, name: /other/ });
    expect(boxText(box())).toBe("");
    window.location.hash = "#/p/prj_1";
    await main().findByRole("heading", { level: 1, name: /webapp/ });
    expect(boxText(box())).toBe("half a thought");
    await user.clear(box());
  });

  it("cannot start anything without the operate scope, and says so", async () => {
    const w = await open({ scopes: ["read"] });
    expect(boxDisabled(box())).toBe(true);
    expect(main().getByText(/cannot start sessions/)).toBeTruthy();
    expect(
      (main().getByRole("button", { name: "Start session" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(w.calls("session/create")).toHaveLength(0);
  });

  it("lists the project's sessions", async () => {
    await open();
    const sessions = within(main().getByRole("region", { name: "Sessions" }));
    expect(sessions.getByRole("link", { name: /Earlier work/ }).getAttribute("href")).toBe(
      "#/s/ses_1",
    );
  });

  it("has the project's settings and archiving behind its menu", async () => {
    const user = userEvent.setup();
    const w = await open();
    // Nothing of the settings is on this page.
    expect(main().queryByRole("region", { name: "Trust" })).toBeNull();
    expect(main().queryByRole("region", { name: "Archived sessions" })).toBeNull();
    const menu = main().getByRole("button", { name: "More actions for webapp" });
    await user.click(menu);
    await user.click(screen.getByRole("menuitem", { name: "Archive project" }));
    expect(await main().findByText(/This project is archived/)).toBeTruthy();
    expect(w.calls("project/update")[0]).toEqual(
      expect.objectContaining({ project_id: "prj_1", archived: true }),
    );
    // An archived project is no longer offered archiving, only its settings.
    await user.click(main().getByRole("button", { name: "More actions for webapp" }));
    expect(
      within(screen.getByRole("menu"))
        .getAllByRole("menuitem")
        .map((i) => i.textContent),
    ).toEqual(["Project settings"]);
    await user.click(screen.getByRole("menuitem", { name: "Project settings" }));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_1/settings"));
    expect(
      await main().findByRole("heading", { level: 1, name: /Settings of webapp/ }),
    ).toBeTruthy();
    expect(main().getByRole("region", { name: "Trust" })).toBeTruthy();
    // And back to the page that starts a session.
    await user.click(main().getByRole("link", { name: "Start a session in this project" }));
    await waitFor(() => expect(window.location.hash).toBe("#/p/prj_1"));
  });
});
