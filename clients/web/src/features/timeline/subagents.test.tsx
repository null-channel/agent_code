import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { openConversation, SID } from "./test-app";
import { agentText, permissionRequest, toolCall, turn } from "./test-builders";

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
