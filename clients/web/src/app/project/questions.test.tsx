import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { AGENT, World } from "../sidebar/test-world";

describe("Questions", () => {
  it("asks without a project, keeps a separate history and treats @paths as text", async () => {
    const user = userEvent.setup();
    const w = new World([], []);
    w.agents = [{ ...AGENT, capabilities: { ...AGENT.capabilities, permission_modes: [] } }];
    const base = w.server.handler;
    w.server.handler = (req, s) => {
      if (req.method !== "session/create") return base(req, s);
      const { session } = base(req, s) as { session: object };
      return { session: { ...session, workspace: { mode: "questions" } } };
    };
    w.render();
    await user.click(await screen.findByRole("link", { name: "Ask a question" }));
    const box = await screen.findByRole("textbox", { name: "Your question" });
    await screen.findByRole("radio", { name: /Helper/ });
    await user.type(box, "What does @mention mean?{Enter}");
    await waitFor(() => expect(w.calls("turn/start")).toHaveLength(1));
    expect(w.calls("agent/list")).toContainEqual({ project_id: "prj_questions" });
    expect(w.calls("session/create")).toEqual([
      {
        project_id: "prj_questions",
        agent_id: "helper",
        workspace: { mode: "questions" },
        idempotency_key: expect.any(String),
      },
    ]);
    expect(w.calls("turn/start")[0]?.input).toEqual([
      { type: "text", text: "What does @mention mean?" },
    ]);
    expect(
      within(screen.getByTestId("sidebar")).getByRole("region", { name: "Ungrouped" }),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Show changes" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Attach images" })).toBeNull();
    const prompt = await screen.findByRole("combobox", { name: "Prompt" });
    await user.type(prompt, "@file{Enter}");
    await waitFor(() => expect(w.calls("turn/start")).toHaveLength(2));
    expect(w.calls("turn/start")[1]?.input).toEqual([{ type: "text", text: "@file" }]);
    expect(w.calls("fs/search")).toEqual([]);
    expect(w.calls("project/add")).toEqual([]);
  });

  it("keeps the question private if the server returns an ordinary workspace", async () => {
    const user = userEvent.setup();
    const w = new World([], []).render();
    await user.click(await screen.findByRole("link", { name: "Ask a question" }));
    await screen.findByRole("radio", { name: /Helper/ });
    await user.type(
      await screen.findByRole("textbox", { name: "Your question" }),
      "private{Enter}",
    );
    await screen.findByText(/could not start a text-only conversation/);
    expect(w.calls("turn/start")).toEqual([]);
  });
});
