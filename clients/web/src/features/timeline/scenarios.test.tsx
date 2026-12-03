// Every recorded scenario, played message by message into a session store with the timeline
// mounted on it: it renders without an error and shows each scenario's key content.

import type { SessionView } from "@agentcode/client";
import type { AnyItem } from "@agentcode/protocol";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { loadTranscript } from "../../test/fixtures";
import { playScenario, scenarioNames, scenarioSessions } from "./test-helpers";

function timeline(): HTMLElement {
  return screen.getByTestId("timeline");
}

function topLevel(view: SessionView): AnyItem[] {
  const held = new Set<string>();
  for (const t of view.turns) for (const i of t.items) held.add(i.id);
  for (const g of view.orphans) for (const i of g.items) held.add(i.id);
  const all = [...view.orphans.flatMap((g) => g.items), ...view.turns.flatMap((t) => t.items)];
  return all.filter((i) => i.parent_id === undefined || !held.has(i.parent_id));
}

/**
 * A whole recording played message by message takes one to two seconds (`paging` and
 * `long_reply` replay hundreds of events); on a loaded machine that went past the default
 * five seconds once. These tests wait for nothing but the replay, so a longer limit only
 * removes that false failure.
 */
const SCENARIO_TIMEOUT = 30_000;

describe("every recorded scenario", () => {
  for (const name of scenarioNames()) {
    it(
      `renders ${name}`,
      async () => {
        const errors = vi.spyOn(console, "error");
        const sessions = scenarioSessions(loadTranscript(name));
        for (const key of sessions.keys()) {
          const { store, rendered } = await playScenario(name, key);
          const view = store.getSnapshot();
          if (view.session !== null) {
            const root = timeline();
            // Every turn has its header and every top-level item its row (undone turns are
            // collapsed, so their items are not shown).
            for (const t of view.turns) {
              expect(root.querySelector(`[data-turn="${t.turn.id}"]`), t.turn.id).not.toBeNull();
            }
            const shown = new Set(
              view.turns.filter((t) => t.turn.rewound_at === undefined).flatMap((t) => t.items),
            );
            for (const item of topLevel(view)) {
              if (!shown.has(item) && !view.orphans.some((g) => g.items.includes(item))) continue;
              expect(root.querySelector(`[data-item-id="${item.id}"]`), item.id).not.toBeNull();
            }
            // The user's words and the agent's last words are on screen.
            const items = view.turns.flatMap((t) => t.items);
            const prompt = items.find((i) => i.kind === "user_message");
            if (prompt !== undefined && shown.has(prompt)) {
              const text = (prompt as { content: { type: string; text?: string }[] }).content.find(
                (b) => b.type === "text",
              )?.text;
              if (text !== undefined) expect(root.textContent).toContain(text.split("\n")[0]);
            }
          }
          rendered.unmount();
        }
        expect(errors).not.toHaveBeenCalled();
      },
      SCENARIO_TIMEOUT,
    );
  }
});

describe("scenario content", () => {
  it(
    "long_reply: the streamed reply is whole",
    async () => {
      const { store } = await playScenario("long_reply");
      const msg = store
        .getSnapshot()
        .turns.flatMap((t) => t.items)
        .find((i) => i.kind === "agent_message") as { id: string; text: string };
      const el = timeline().querySelector(`[data-item-id="${msg.id}"]`) as HTMLElement;
      const plain = (s: string | null | undefined) => (s ?? "").replace(/\s+/g, " ").trim();
      expect(msg.text.length).toBeGreaterThan(4000);
      await waitFor(() => expect(plain(el.textContent)).toContain(plain(msg.text.slice(-120))));
      expect(plain(el.textContent)).toContain(plain(msg.text.slice(0, 120)));
      expect(el.querySelector('[data-agent-message=""]')).not.toBeNull();
    },
    SCENARIO_TIMEOUT,
  );

  it("reasoning_reply: reasoning is collapsed and opens", async () => {
    await playScenario("reasoning_reply");
    const button = screen.getByRole("button", { name: /Reasoning/ });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
  });

  it("tool_diff: the edit shows lines added and removed, and the diff when opened", async () => {
    await playScenario("tool_diff");
    const tool = timeline().querySelector('[data-tool-call=""]') as HTMLElement;
    expect(tool.querySelector('[data-tool-kind="edit"]')).not.toBeNull();
    expect(tool.querySelector("[data-diff-summary]")?.textContent).toMatch(/\+\d+ -\d+/);
    fireEvent.click(within(tool).getAllByRole("button")[0] as HTMLElement);
    expect(tool.querySelector('[data-diff=""]')).not.toBeNull();
    expect(tool.querySelector('pre[data-language="diff"]')).not.toBeNull();
  });

  it("command_output: the command, its streamed output and its exit code", async () => {
    const { store } = await playScenario("command_output");
    const item = store
      .getSnapshot()
      .turns.flatMap((t) => t.items)
      .find((i) => i.kind === "tool_call") as AnyItem & {
      content: { type: string; command: string; output: string; exit_code?: number }[];
    };
    const term = item.content.find((c) => c.type === "terminal");
    const tool = timeline().querySelector(`[data-item-id="${item.id}"]`) as HTMLElement;
    fireEvent.click(within(tool).getAllByRole("button")[0] as HTMLElement);
    expect(tool.querySelector("[data-terminal-output]")?.textContent).toBe(term?.output);
    expect(tool.textContent).toContain(term?.command);
    expect(tool.querySelector("[data-exit-code]")?.getAttribute("data-exit-code")).toBe(
      String(term?.exit_code),
    );
    expect(within(tool).getByRole("button", { name: "Copy command" })).toBeTruthy();
  });

  it("plan: a checklist whose entries end completed", async () => {
    const { store } = await playScenario("plan");
    const plan = screen.getByRole("region", { name: "Plan" });
    const entries = plan.querySelectorAll("[data-plan-status]");
    const held = store
      .getSnapshot()
      .turns.flatMap((t) => t.items)
      .filter((i) => i.kind === "plan");
    expect(held).toHaveLength(1);
    const want = (held[0] as unknown as { entries: { status: string }[] }).entries;
    expect([...entries].map((e) => e.getAttribute("data-plan-status"))).toEqual(
      want.map((e) => e.status),
    );
  });

  it("subagent: the subagent's items nest under its tool call", async () => {
    const { store } = await playScenario("subagent");
    const items = store.getSnapshot().turns.flatMap((t) => t.items);
    const nested = items.filter((i) => i.parent_id !== undefined);
    expect(nested.length).toBeGreaterThan(0);
    for (const child of nested) {
      const parent = timeline().querySelector(`[data-item-id="${child.parent_id}"]`) as HTMLElement;
      const steps = within(parent).getByRole("list", { name: "Steps inside" });
      expect(steps.querySelector(`[data-item-id="${child.id}"]`)).not.toBeNull();
    }
  });

  it("failed_turn and interrupted_turn say how the turn ended", async () => {
    const failed = await playScenario("failed_turn");
    expect(timeline().querySelector('[data-turn-end="failed"]')?.textContent).toContain("failed");
    const turn = failed.store.getSnapshot().turns.at(-1)?.turn;
    if (turn?.error !== undefined) {
      expect(timeline().querySelector("[data-turn-error]")?.textContent).toBe(turn.error);
    }
    failed.rendered.unmount();
    await playScenario("interrupted_turn");
    expect(timeline().querySelector('[data-turn-end="interrupted"]')).not.toBeNull();
  });

  it("revert: undone turns are collapsed, marked, and open on request", async () => {
    const { store } = await playScenario("revert");
    const undone = store.getSnapshot().turns.filter((t) => t.turn.rewound_at !== undefined);
    expect(undone.length).toBe(2);
    for (const t of undone) {
      const header = timeline().querySelector(`[data-turn="${t.turn.id}"]`) as HTMLElement;
      expect(header.querySelector("[data-undone]")?.textContent).toBe("Undone");
      for (const i of t.items) {
        expect(timeline().querySelector(`[data-item-id="${i.id}"]`)).toBeNull();
      }
    }
    const first = undone[0];
    if (first === undefined) throw new Error("no undone turn");
    const header = timeline().querySelector(`[data-turn="${first.turn.id}"]`) as HTMLElement;
    await act(async () => fireEvent.click(within(header).getByRole("button")));
    for (const i of first.items) {
      expect(timeline().querySelector(`[data-item-id="${i.id}"]`)).not.toBeNull();
    }
  });

  it("permission_allowed: the answered request is recorded in place", async () => {
    const { store } = await playScenario("permission_allowed");
    const req = store.getSnapshot().requests[0];
    if (req === undefined) throw new Error("no request");
    const record = timeline().querySelector(`[data-request-record="${req.id}"]`) as HTMLElement;
    expect(record).not.toBeNull();
    expect(record.textContent).toContain("Permission:");
    expect(record.querySelector("[data-request-answer]")?.textContent).toBe("Allow once");
    expect(record.textContent).toContain(`by ${req.resolved_by?.client}`);
    // In place: inside the tool call it was about.
    const tool = timeline().querySelector(`[data-item-id="${req.item_id}"]`) as HTMLElement;
    expect(tool.contains(record)).toBe(true);
  });

  it("question: the answer is recorded", async () => {
    const { store } = await playScenario("question");
    const req = store.getSnapshot().requests[0];
    if (req === undefined) throw new Error("no request");
    const record = timeline().querySelector(`[data-request-record="${req.id}"]`) as HTMLElement;
    expect(record.textContent).toContain("dev");
  });

  it("image: an image whose data was left out is fetched in full and shown", async () => {
    const created: Blob[] = [];
    Object.assign(URL, {
      createObjectURL: vi.fn((b: Blob) => {
        created.push(b);
        return `blob:test/${created.length}`;
      }),
      revokeObjectURL: vi.fn(),
    });
    try {
      const { call } = await playScenario("image");
      await waitFor(() => expect(timeline().querySelector("img")).not.toBeNull());
      expect(call).toHaveBeenCalledWith(
        "session/item",
        expect.objectContaining({ item_id: "itm_0001" }),
      );
      expect(call).toHaveBeenCalledTimes(1);
      expect(timeline().querySelector("img")?.getAttribute("src")).toBe("blob:test/1");
      expect(created[0]?.type).toBe("image/png");
    } finally {
      Reflect.deleteProperty(URL, "createObjectURL");
      Reflect.deleteProperty(URL, "revokeObjectURL");
    }
  });
});
