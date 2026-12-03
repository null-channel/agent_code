// Review fixes: a long session with older history does not page on open (only when the
// person scrolls up), and switching sessions in a mounted timeline starts the new one at
// its end.

import type { AnyItem, SessionId } from "@agentcode/protocol";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { agentText, turn, turnView, userText } from "./test-builders";
import {
  fakeClient,
  fakeLayout,
  makeView,
  mount,
  recordedSession,
  viewStore,
} from "./test-helpers";

let restore: () => void = () => {};
beforeEach(() => {
  restore = fakeLayout(400, 40);
});
afterEach(() => restore());

function scroller(): HTMLElement {
  return screen.getByRole("region", { name: "Conversation" });
}

function distanceFromEnd(el: HTMLElement): number {
  return el.scrollHeight - el.scrollTop - el.clientHeight;
}

function longView(sessionId: SessionId, label: string, hasOlder: boolean, count = 50) {
  const session = { ...recordedSession(), id: sessionId };
  const t = turn(session.id, 5);
  const items: AnyItem[] = [userText(t, "go")];
  for (let i = 0; i < count; i++) items.push(agentText(t, `${label} ${i}`));
  return makeView(session, { hasOlder, turns: [turnView(t, items)] });
}

describe("older history on open", () => {
  it("does not load older items until the person scrolls up", async () => {
    const store = viewStore(longView("ses_long" as SessionId, "message", true));
    const client = fakeClient(() => new Promise<boolean>(() => {}));
    mount(store, undefined, client);
    const el = scroller();
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));
    await act(async () => new Promise((r) => setTimeout(r, 50)));
    expect(client.loadOlder).not.toHaveBeenCalled();

    await act(async () => {
      el.scrollTop = 0;
      fireEvent.scroll(el);
    });
    await waitFor(() => expect(client.loadOlder).toHaveBeenCalledTimes(1));
  });

  it("loads older items by itself when the top stays near after following the end", async () => {
    // A little more than a screen: the first row stays mounted at the end.
    const store = viewStore(longView("ses_short" as SessionId, "message", true, 10));
    const client = fakeClient(() => new Promise<boolean>(() => {}));
    mount(store, undefined, client);
    await waitFor(() => expect(distanceFromEnd(scroller())).toBeLessThan(48));
    await waitFor(() => expect(client.loadOlder).toHaveBeenCalledTimes(1));
  });
});

describe("switching sessions", () => {
  it("starts the next session at its end even when the last one was scrolled up", async () => {
    const a = longView("ses_a" as SessionId, "alpha", false);
    const b = longView("ses_b" as SessionId, "beta", false);
    const store = viewStore(a);
    mount(store);
    const el = scroller();
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));
    await act(async () => {
      const s = scroller();
      s.scrollTop = 200;
      fireEvent.scroll(s);
    });
    await screen.findByRole("button", { name: /Jump to latest/ });

    await act(async () => store.set(b));
    await waitFor(() => expect(screen.getByText("beta 49")).toBeTruthy());
    await waitFor(() => expect(distanceFromEnd(scroller())).toBeLessThan(48));
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
  });
});
