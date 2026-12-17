import { emptyView, type SessionView, ValueStore } from "@agentcode/client";
import { afterEach, expect, it, vi } from "vitest";
import { sessionFrames } from "./session-frames";

afterEach(() => vi.useRealTimers());

it("coalesces streaming edits, flushes durable events and cancels on session switch", () => {
  vi.useFakeTimers();
  const runningTurn = {
    id: "trn_1",
    session_id: "ses_1",
    index: 0,
    started_at: "2026-01-01T00:00:00Z",
    status: "running",
    usage: {},
  } as const;
  const source = new ValueStore<SessionView>({
    ...emptyView("ses_1"),
    lastSeq: 1,
    runningTurn,
    turns: [{ turn: runningTurn, items: [] }],
  });
  const store = sessionFrames(source);
  const notify = vi.fn();
  const unsubscribe = store.subscribe(notify);
  const edit = (text: string) =>
    source.set({
      ...source.getSnapshot(),
      turns: [
        {
          turn: runningTurn,
          items: [
            {
              id: "itm_1",
              turn_id: runningTurn.id,
              status: "in_progress",
              kind: "agent_message",
              created_at: runningTurn.started_at,
              text,
            },
          ],
        },
      ],
    });
  for (let i = 0; i < 100; i++) edit(String(i));
  expect(notify).not.toHaveBeenCalled();
  vi.advanceTimersToNextFrame();
  expect(notify).toHaveBeenCalledTimes(1);
  expect(store.getSnapshot().turns[0]?.items[0]).toMatchObject({ text: "99" });
  edit("more");
  source.set({ ...source.getSnapshot(), lastSeq: 2 });
  expect(notify).toHaveBeenCalledTimes(2);
  vi.advanceTimersToNextFrame();
  expect(notify).toHaveBeenCalledTimes(2);
  edit("last");
  unsubscribe();
  vi.advanceTimersToNextFrame();
  expect(notify).toHaveBeenCalledTimes(2);
});
