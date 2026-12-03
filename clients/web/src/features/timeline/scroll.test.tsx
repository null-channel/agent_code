// Following the end, staying put when scrolled up, jumping back down, and loading older
// history as the person scrolls up, keeping their place. jsdom has no layout, so these tests
// give it one (`fakeLayout`: a 400 px viewport, 40 px rows).

import { applyEvent, SessionStore } from "@agentcode/client";
import type { AnyItem, SessionId } from "@agentcode/protocol";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { loadTranscript } from "../../test/fixtures";
import { agentText, started, turn, turnView, userText } from "./test-builders";
import {
  applyStep,
  fakeClient,
  fakeLayout,
  makeView,
  mount,
  recordedSession,
  scenarioSessions,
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

function scrollTo(el: HTMLElement, top: number) {
  el.scrollTop = top;
  fireEvent.scroll(el);
}

function distanceFromEnd(el: HTMLElement): number {
  return el.scrollHeight - el.scrollTop - el.clientHeight;
}

function session50() {
  const session = recordedSession();
  const t = turn(session.id, 0, { status: "running" });
  const items: AnyItem[] = [userText(t, "go")];
  for (let i = 0; i < 50; i++) items.push(agentText(t, `message ${i}`));
  const store = viewStore(makeView(session, { turns: [turnView(t, items)] }));
  return { session, t, items, store };
}

async function addItem(
  store: ReturnType<typeof viewStore>,
  sessionId: SessionId,
  it: AnyItem,
  n: number,
) {
  await act(async () => store.set(applyEvent(store.getSnapshot(), started(sessionId, it, n)).view));
}

describe("following the end", () => {
  it("starts at the end and follows new items while there", async () => {
    const { session, t, store } = session50();
    mount(store);
    const el = scroller();
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));
    expect(screen.getByText("message 49")).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull(),
    );

    for (let i = 0; i < 5; i++) await addItem(store, session.id, agentText(t, `new ${i}`), i + 1);
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));
    expect(screen.getByText("new 4")).toBeTruthy();
  });

  it("stays put when scrolled up, and a control jumps back down", async () => {
    const { session, t, store } = session50();
    mount(store);
    const el = scroller();
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));

    await act(async () => scrollTo(el, 400));
    const jump = await screen.findByRole("button", { name: /Jump to latest/ });
    for (let i = 0; i < 5; i++) await addItem(store, session.id, agentText(t, `new ${i}`), i + 1);
    expect(el.scrollTop).toBe(400);
    expect(screen.queryByText("new 4")).toBeNull();

    await act(async () => fireEvent.click(jump));
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));
    expect(screen.queryByRole("button", { name: /Jump to latest/ })).toBeNull();
    // Following again: the next item is followed.
    await addItem(store, session.id, agentText(t, "after the jump"), 6);
    await waitFor(() => expect(screen.getByText("after the jump")).toBeTruthy());
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));
  });
});

describe("older history", () => {
  it("pages back through a recorded session as the top comes into view", async () => {
    const t = loadTranscript("paging");
    const steps = scenarioSessions(t).get("b/ses_0001") ?? [];
    const pages = steps.filter((s) => s.kind === "page");
    expect(pages).toHaveLength(2);
    const store = new SessionStore("ses_0001" as SessionId);
    const first = steps[0];
    if (first === undefined) throw new Error("no subscribe");
    applyStep(store, first);
    expect(store.getSnapshot().hasOlder).toBe(true);

    const client = fakeClient(async () => {
      const page = pages.shift();
      if (page === undefined) return false;
      applyStep(store, page);
      return true;
    });
    mount(store, undefined, client);
    await waitFor(() => expect(client.loadOlder).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(store.getSnapshot().hasOlder).toBe(false));
    expect(client.loadOlder).toHaveBeenCalledWith("ses_0001");
    await waitFor(() => expect(document.querySelector("[data-older]")).toBeNull());
    // The oldest turn and its items are on screen.
    expect(document.querySelector('[data-turn="trn_0001"]')).not.toBeNull();
    expect(document.querySelector('[data-item-id="itm_0001"]')).not.toBeNull();
  });

  it("keeps the person's place when older items arrive above", async () => {
    const session = recordedSession();
    const oldTurn = turn(session.id, 0);
    const older: AnyItem[] = [];
    for (let i = 0; i < 30; i++) older.push(agentText(oldTurn, `older ${i}`));
    const newTurn = turn(session.id, 1);
    const newer: AnyItem[] = [];
    for (let i = 0; i < 30; i++) newer.push(agentText(newTurn, `newer ${i}`));
    const store = viewStore(
      makeView(session, { hasOlder: true, turns: [turnView(newTurn, newer)] }),
    );
    let release: () => void = () => {};
    const client = fakeClient(
      () =>
        new Promise<boolean>((resolve) => {
          release = () => {
            store.set(
              makeView(session, {
                hasOlder: false,
                turns: [turnView(oldTurn, older), turnView(newTurn, newer)],
              }),
            );
            resolve(true);
          };
        }),
    );
    mount(store, undefined, client);
    const el = scroller();
    await waitFor(() => expect(distanceFromEnd(el)).toBeLessThan(48));

    // Scroll to the top: the older page is asked for.
    await act(async () => scrollTo(el, 0));
    await waitFor(() => expect(client.loadOlder).toHaveBeenCalledTimes(1));
    expect(screen.getByText("Loading earlier items…")).toBeTruthy();
    const before = screen.getByText("newer 0").closest("[data-index]") as HTMLElement;
    const offsetBefore = rowTop(before) - el.scrollTop;

    await act(async () => release());
    // The row that was at the top stays where it was on screen.
    const after = (await screen.findByText("newer 0")).closest("[data-index]") as HTMLElement;
    expect(el.scrollTop).toBeGreaterThan(0);
    expect(Math.abs(rowTop(after) - el.scrollTop - offsetBefore)).toBeLessThanOrEqual(40);
  });

  it("offers a retry when a page fails, without retrying by itself", async () => {
    const session = recordedSession();
    const t = turn(session.id, 3);
    const store = viewStore(
      makeView(session, { hasOlder: true, turns: [turnView(t, [agentText(t, "only")])] }),
    );
    const client = fakeClient(() => Promise.reject(new Error("offline")));
    mount(store, undefined, client);
    const retry = await screen.findByRole("button", { name: /Try again/ });
    expect(client.loadOlder).toHaveBeenCalledTimes(1);
    await act(async () => fireEvent.click(retry));
    await waitFor(() => expect(client.loadOlder).toHaveBeenCalledTimes(2));
  });
});

function rowTop(row: HTMLElement): number {
  const m = /translateY\((-?[\d.]+)px\)/.exec(row.style.transform);
  return m === null ? Number.NaN : Number(m[1]);
}
