// Streaming: thousands of deltas grow one item and re-render nothing else.

import { applyEvent, type SessionView } from "@agentcode/client";
import type { AnyItem } from "@agentcode/protocol";
import { act, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { renderProbe } from "./state";
import {
  agentText,
  delta,
  item,
  started,
  toolCall,
  turn,
  turnView,
  userText,
} from "./test-builders";
import { fakeLayout, makeView, mount, recordedSession, viewStore } from "./test-helpers";

afterEach(() => {
  renderProbe.listener = null;
});

function longSession() {
  const session = recordedSession();
  const done = turn(session.id, 0);
  const items: AnyItem[] = [];
  for (let i = 0; i < 100; i++) {
    items.push(userText(done, `question ${i}`));
    items.push(agentText(done, `answer **${i}**`));
    items.push(
      toolCall(done, "execute", [
        {
          type: "terminal",
          command: `echo ${i}`,
          output: `${i}\n`,
          exit_code: 0,
          truncated: false,
        },
      ]),
    );
  }
  const live = turn(session.id, 1, { status: "running" });
  const prompt = userText(live, "write a lot");
  const tool = toolCall(
    live,
    "execute",
    [{ type: "terminal", command: "cargo test", output: "", truncated: false }],
    { status: "in_progress" },
  );
  const reply = agentText(live, "", { status: "in_progress" });
  const view = makeView(session, {
    turns: [turnView(done, items), turnView(live, [prompt, tool, reply])],
  });
  return { session, view, items, prompt, tool, reply };
}

function countRenders(): Map<string, number> {
  const counts = new Map<string, number>();
  renderProbe.listener = (key) => counts.set(key, (counts.get(key) ?? 0) + 1);
  return counts;
}

async function stream(
  store: ReturnType<typeof viewStore>,
  events: number,
  perAct: number,
  make: (i: number) => Parameters<typeof applyEvent>[1],
) {
  for (let i = 0; i < events; i += perAct) {
    await act(async () => {
      let v: SessionView = store.getSnapshot();
      for (let j = i; j < Math.min(events, i + perAct); j++) v = applyEvent(v, make(j)).view;
      store.set(v);
    });
  }
}

describe("streaming", () => {
  it.each(["agent_message", "reasoning"])(
    "%s shows large streams as live text and formats them on completion",
    async (kind) => {
      const session = recordedSession();
      const t = turn(session.id, 0, { status: "running" });
      const start = "# Results\n\n";
      const live =
        kind === "reasoning"
          ? item(t, { kind, text: start, summarized: false }, { status: "in_progress" })
          : agentText(t, start, { status: "in_progress" });
      const store = viewStore(makeView(session, { turns: [turnView(t, [live])] }));
      const { container, getByRole } = mount(store);
      if (kind === "reasoning") fireEvent.click(getByRole("button", { name: /Reasoning/ }));
      await waitFor(() => expect(container.querySelector("h1")?.textContent).toBe("Results"));

      const body = `<img src="x">\n\n${"long line ".repeat(500)}`;
      await stream(store, 1, 1, () => delta(session.id, live.id, body));
      const row = container.querySelector(`[data-item-id="${live.id}"]`);
      expect(row?.querySelector("h1, img")).toBeNull();
      expect(row?.querySelector("p")?.textContent).toBe(start + body);
      const end = "\n\n**Done**";
      await stream(store, 1, 1, () => delta(session.id, live.id, end));
      expect(row?.querySelector("p")?.textContent).toBe(start + body + end);

      const done = { ...live, text: start + body + end, status: "completed" };
      await act(async () => store.set(makeView(session, { turns: [turnView(t, [done])] })));
      expect(row?.querySelector("h1")?.textContent).toBe("Results");
      expect(row?.querySelector("strong")?.textContent).toBe("Done");
      expect(row?.querySelector("img")).toBeNull();
    },
  );

  it("several thousand text deltas re-render only the growing message", {
    timeout: 60_000,
  }, async () => {
    const { session, view, reply, prompt } = longSession();
    const store = viewStore(view);
    const { container } = mount(store);
    const counts = countRenders();

    await stream(store, 3000, 10, (i) => delta(session.id, reply.id, `w${i} `));

    const live = container.querySelector(`[data-item-id="${reply.id}"]`);
    expect(live?.textContent).toContain("w2999");
    // The growing message rendered once per update...
    expect(counts.get(reply.id)).toBeGreaterThanOrEqual(300);
    // ...and every other item and row a bounded number of times (here: never).
    const others = [...counts].filter(([k]) => k !== reply.id && k !== `row:${reply.id}`);
    const worst = Math.max(0, ...others.map(([, n]) => n));
    expect(worst).toBeLessThanOrEqual(2);
    expect(counts.get(prompt.id) ?? 0).toBeLessThanOrEqual(2);
  });

  it("terminal output grows in place, and so does it inside a virtualised list", async () => {
    const restore = fakeLayout(400, 40);
    try {
      const { session, view, tool } = longSession();
      const store = viewStore(view);
      const { container } = mount(store);
      const el = container.querySelector(`[data-item-id="${tool.id}"]`) as HTMLElement;
      expect(el).not.toBeNull();
      // Open it to see the output.
      await act(async () => (el.querySelector("button") as HTMLButtonElement).click());
      const counts = countRenders();
      await stream(store, 2000, 20, (i) => delta(session.id, tool.id, `line ${i}\n`, "output"));
      const out = container.querySelector(`[data-item-id="${tool.id}"] [data-terminal-output]`);
      expect(out?.textContent).toContain("line 1999");
      const others = [...counts].filter(([k]) => k !== tool.id && k !== `row:${tool.id}`);
      expect(Math.max(0, ...others.map(([, n]) => n))).toBeLessThanOrEqual(2);
      // Only the rows near the viewport are mounted.
      expect(container.querySelectorAll("[data-item-id]").length).toBeLessThan(60);
    } finally {
      restore();
    }
  });

  it("a new item renders itself and leaves the others alone", async () => {
    const { session, view, items } = longSession();
    const store = viewStore(view);
    mount(store);
    const counts = countRenders();
    const live = view.turns[1]?.turn;
    if (live === undefined) throw new Error("no live turn");
    const added = agentText(live, "a new paragraph");
    await act(async () =>
      store.set(applyEvent(store.getSnapshot(), started(session.id, added, 1)).view),
    );
    expect(counts.get(added.id)).toBe(1);
    for (const i of items) expect(counts.get(i.id) ?? 0).toBe(0);
  });
});
