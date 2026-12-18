import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { openConversation, SID } from "./test-app";
import { agentText, permissionRequest, toolCall, turn, userText } from "./test-builders";

it("opens the parent session's live tasks and keeps a selected task through updates", async () => {
  const t = turn(SID, 0, { status: "running" });
  const first = toolCall(t, "subagent", [], {
    status: "in_progress",
    tool: { kind: "subagent", name: "delegate", title: "Find tests" },
  });
  const step = agentText(t, "Found src/tests", { parent_id: first.id });
  const second = toolCall(t, "subagent", [], {
    parent_id: first.id,
    status: "in_progress",
    tool: { kind: "subagent", name: "delegate", title: "Check assertions" },
  });
  const s = await openConversation(
    { turns: [t], items: [first, step, second] },
    { requests: [permissionRequest(SID, t, { item_id: second.id })] },
  );
  const link = await screen.findByRole("link", { name: /2 subagents.*2 running/ });
  fireEvent.click(link);
  const tasks = within(await screen.findByRole("list", { name: "Delegated tasks" }));
  const details = within(screen.getByRole("region", { name: "Subagent activity" }));
  expect(
    tasks
      .getByRole("button", { name: /Check assertions.*From Find tests/ })
      .getAttribute("aria-pressed"),
  ).toBe("true");
  expect(details.getByRole("link", { name: "Answer in conversation" }).getAttribute("href")).toBe(
    `#/s/${SID}`,
  );
  fireEvent.click(tasks.getByRole("button", { name: /Find tests.*2 steps/ }));
  await details.findByText("Found src/tests");
  s.event("item.completed", { item: { ...second, status: "failed" } });
  await waitFor(() => expect(link.textContent).toContain("1 failed"));
  expect(details.getByText("Found src/tests")).toBeTruthy();
  expect(s.calls("session/subscribe")).toHaveLength(1);
});

it("can load earlier delegations and inspect their results", async () => {
  const t = turn(SID, 1);
  const earlier = turn(SID, 0);
  const old = toolCall(earlier, "subagent", [
    { type: "text", text: "Earlier result", truncated: false },
  ]);
  const recent = toolCall(t, "subagent", []);
  await openConversation(
    { turns: [t], items: [recent] },
    {
      hasOlder: true,
      tab: "subagents",
      handler: (req) =>
        req.method === "session/items"
          ? { has_older: false, turns: [earlier], items: [old], requests: [] }
          : {},
    },
  );
  fireEvent.click(await screen.findByRole("button", { name: "Load earlier history" }));
  const tasks = within(screen.getByRole("list", { name: "Delegated tasks" }));
  fireEvent.click(await tasks.findByRole("button", { name: /Turn 1/ }));
  await screen.findByText("Earlier result");
  expect(screen.queryByRole("button", { name: "Load earlier history" })).toBeNull();
});

it("adds the tracker when a driver first delegates during a live turn", async () => {
  const t = turn(SID, 0, { status: "running" });
  const s = await openConversation({ turns: [t], items: [agentText(t, "Beginning")] });
  expect(screen.queryByRole("tab", { name: "Subagents" })).toBeNull();
  const task = toolCall(t, "subagent", [], { status: "in_progress" });
  s.event("item.started", { item: task });
  fireEvent.click(await screen.findByRole("tab", { name: "Subagents" }));
  const details = within(await screen.findByRole("region", { name: "Subagent activity" }));
  s.event("item.completed", { item: agentText(t, "Results arrived", { parent_id: task.id }) });
  await details.findByText("Results arrived");
});

it("shows a legacy interaction as a named agent and keeps its quick view open through completion", async () => {
  const t = turn(SID, 0, { status: "running" });
  const marker = (kind: string) =>
    toolCall(t, "other", [], {
      tool: { kind: "other", name: "subAgentActivity" },
      input: {
        type: "subAgentActivity",
        agentThreadId: "one",
        agentPath: "/root/client",
        kind,
        model: null,
      },
    });
  const s = await openConversation({ turns: [t], items: [marker("interacted")] });
  const bar = within(await screen.findByRole("region", { name: "Running subagents" }));
  expect(bar.getByRole("link", { name: /1 running/ }).getAttribute("href")).toBe(
    `#/s/${SID}/subagents`,
  );
  expect(screen.queryByText("subAgentActivity")).toBeNull();
  fireEvent.click(bar.getByRole("button", { name: "/root/client" }));
  const quick = within(await screen.findByRole("dialog", { name: "Subagent activity" }));
  expect(quick.getByText("Running")).toBeTruthy();
  s.event("item.completed", { item: marker("completed") });
  await waitFor(() =>
    expect(screen.queryByRole("region", { name: "Running subagents" })).toBeNull(),
  );
  expect(quick.getByText("/root/client", { selector: "h3 bdi" })).toBeTruthy();
  expect(quick.getByText("Done", { selector: "header span" })).toBeTruthy();
  fireEvent.click(quick.getByRole("link", { name: "View all subagents" }));
  const tasks = within(await screen.findByRole("list", { name: "Delegated tasks" }));
  expect(tasks.getAllByRole("button")).toHaveLength(1);
  expect(tasks.getByRole("button", { name: /Done.*client/ })).toBeTruthy();
});

it("inspects one of several live agents without changing the conversation", async () => {
  const t = turn(SID, 0, { status: "running" });
  const first = toolCall(t, "subagent", [], {
    status: "in_progress",
    input: { agent: "/root/tests", prompt: "Check the test suite", model: "small" },
  });
  const second = toolCall(t, "subagent", [], {
    status: "in_progress",
    tool: { kind: "subagent", name: "delegate", title: "Read sources" },
  });
  const s = await openConversation(
    { turns: [t], items: [first, second] },
    {
      requests: [permissionRequest(SID, t, { item_id: first.id })],
    },
  );
  const bar = within(await screen.findByRole("region", { name: "Running subagents" }));
  expect(bar.getByText("2 running")).toBeTruthy();
  expect(bar.getByRole("button", { name: "Read sources" })).toBeTruthy();
  fireEvent.click(bar.getByRole("button", { name: /tests.*Needs answer/ }));
  const quick = within(await screen.findByRole("dialog", { name: "Subagent activity" }));
  expect(quick.getByText("Check the test suite")).toBeTruthy();
  expect(quick.getByText("small")).toBeTruthy();
  expect(quick.queryByText("Read sources")).toBeNull();
  s.event("item.completed", { item: agentText(t, "Found 8 tests", { parent_id: first.id }) });
  await quick.findByText("Found 8 tests");
  fireEvent.click(quick.getByRole("button", { name: "Answer in conversation" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(window.location.hash).toBe(`#/s/${SID}`);
  expect(s.calls("session/subscribe")).toHaveLength(1);
});

it("shows the full child prompt when the description is short and distinguishes the child model", async () => {
  const t = turn(SID, 0);
  const task = toolCall(t, "subagent", [], {
    input: {
      agent: "reviewer",
      description: "Check changes",
      prompt: "Inspect the whole diff.\nExplain any regression.",
      model: "small",
      reasoningEffort: "high",
    },
  });
  await openConversation({ turns: [t], items: [task] }, { tab: "subagents" });
  const panel = within(await screen.findByRole("region", { name: "Subagent activity" }));
  expect(panel.getByText("Check changes")).toBeTruthy();
  expect(panel.getByText(/Inspect the whole diff/, { selector: "bdi" }).textContent).toContain(
    "Explain any regression.",
  );
  expect(panel.getByRole("button", { name: "Copy prompt" })).toBeTruthy();
  expect(panel.getByText("small")).toBeTruthy();
  expect(panel.getByText("high")).toBeTruthy();
});

it("loads the selected historical child's report and labels the parent request separately", async () => {
  const t = turn(SID, 0);
  const input = {
    type: "subAgentActivity",
    kind: "started",
    agentThreadId: "thread",
    agentPath: "/root/client",
    model: "child-model",
    reasoningEffort: "high",
  };
  const start = toolCall(t, "other", [], { input });
  const end = toolCall(t, "other", [], {
    input: { ...input, kind: "completed", model: null, reasoningEffort: null },
  });
  const s = await openConversation(
    { turns: [t], items: [userText(t, "Investigate slowness"), start, end] },
    {
      tab: "subagents",
      handler: (req) =>
        req.method === "session/item"
          ? {
              item: {
                ...start,
                input: {
                  ...input,
                  subagentDetails: {
                    nickname: "Meitner",
                    promptEncrypted: true,
                    updates: ["Inspecting session history"],
                    result: "Linear loading",
                  },
                },
              },
            }
          : {},
    },
  );
  const panel = within(await screen.findByRole("region", { name: "Subagent activity" }));
  await panel.findByText("Meitner");
  expect(panel.getByText("child-model")).toBeTruthy();
  expect(panel.getByText("high")).toBeTruthy();
  expect(panel.getByText(/prompt is encrypted/)).toBeTruthy();
  expect(panel.getByText("Parent request")).toBeTruthy();
  expect(panel.getByText("Investigate slowness")).toBeTruthy();
  expect(panel.getByText("Inspecting session history")).toBeTruthy();
  expect(panel.getByText("Linear loading")).toBeTruthy();
  expect(s.calls("session/item")).toEqual([{ session_id: SID, item_id: start.id }]);
});
