// A long conversation: the cursor moves through rows that are not all drawn (the timeline
// is virtualised), checked against the real layout.

import { Keys } from "../webdriver.ts";
import { check, sleep, type Walk } from "./walk.ts";

/** Thirty turns in the first session, then the conversation's keys. */
export async function longConversation(w: Walk): Promise<void> {
  const { shot, press, js, hash, mode, until, button, shows, done, session, leavePrompt } = w;
  const first = w.state.first;
  await press("gs");
  await session.waitFor("//*[@role='dialog']//input", "the session switcher");
  await press(`first${Keys.enter}`);
  await until("the first session", async () => (await hash()) === first);
  await press("i");
  await until("i is the prompt", async () => (await mode()) === "INSERT");
  const TURNS = 30;
  for (let n = 2; n <= TURNS; n++) {
    await press(`line ${n} of a long conversation${Keys.enter}`);
    await session.waitFor(shows(`You said: line ${n} of a long`), `reply ${n}`, 30_000);
    await until("the turn ended", async () => {
      return js<boolean>(`return ${button("Send")} !== undefined;`);
    });
  }
  await leavePrompt();
  await until("Esc leaves the prompt", async () => (await mode()) === "NORMAL");
  interface View {
    row: string | null;
    text: string;
    top: number;
    bottom: number;
    boxTop: number;
    boxBottom: number;
    scrollTop: number;
    max: number;
    drawn: number;
  }
  /** The cursor's row and where it is in the conversation's scrolling box. */
  const view = () =>
    js<View>(
      `const row = document.activeElement?.closest?.("[data-keys-row]") ?? null;
       const pane = document.querySelector('[data-keys-pane="conversation"]');
       let box = row ?? pane;
       while (box && !(box.scrollHeight > box.clientHeight + 1 &&
                       /(auto|scroll)/.test(getComputedStyle(box).overflowY))) {
         box = box.parentElement;
       }
       const r = row?.getBoundingClientRect();
       const b = box?.getBoundingClientRect();
       return {
         row: row?.getAttribute("data-keys-row") ?? null,
         text: (row?.textContent ?? "").trim().slice(0, 40),
         top: r ? Math.round(r.top) : -1, bottom: r ? Math.round(r.bottom) : -1,
         boxTop: b ? Math.round(b.top) : -1, boxBottom: b ? Math.round(b.bottom) : -1,
         scrollTop: box ? Math.round(box.scrollTop) : -1,
         max: box ? box.scrollHeight - box.clientHeight : -1,
         drawn: pane ? pane.querySelectorAll("[data-keys-row]").length : 0,
       };`,
    );
  const inView = (v: View) =>
    v.row !== null && v.top >= v.boxTop - 1 && v.bottom <= v.boxBottom + 1;
  const say = (v: View) => JSON.stringify(v);
  /** Waits for the cursor to be on a row whose text starts with `start`, in view. */
  const onRow = async (what: string, start: string) => {
    let last: View | null = null;
    for (let i = 0; i < 50; i++) {
      last = await view();
      if (last.text.startsWith(start) && inView(last)) return last;
      await sleep(100);
    }
    throw new Error(`not so after 5 s: ${what} (${last === null ? "" : say(last)})`);
  };

  await press("gg");
  const top = await onRow("gg is the first turn, in view", "Turn 1");
  check(top.scrollTop === 0, `gg scrolls to the top (${say(top)})`);
  check(top.max > 1000, `the conversation is far longer than the window (${top.max}px)`);
  await press("12G");
  await onRow("12G is turn 12", "Turn 12");
  await press("]]");
  await onRow("]] is the next turn", "Turn 13");
  await press("[[");
  await onRow("[[ is the turn before", "Turn 12");
  await press("3]]");
  const fifteen = await onRow("a count goes that many turns on", "Turn 15");
  await press("5j");
  await until("5j moves five rows down, in view", async () => {
    const v = await view();
    return v.row !== fifteen.row && inView(v);
  });
  const beforePage = await view();
  await press("d", [Keys.control]);
  await until("Ctrl-d moves the cursor half a screen down, in view", async () => {
    const v = await view();
    return v.row !== beforePage.row && v.scrollTop > beforePage.scrollTop && inView(v);
  });
  await press("u", [Keys.control]);
  await until("Ctrl-u moves it back up, in view", async () => {
    const v = await view();
    return v.scrollTop <= beforePage.scrollTop + 2 && inView(v);
  });
  await press("zz");
  await until("zz puts the cursor's row in the middle", async () => {
    const v = await view();
    const middle = (v.boxTop + v.boxBottom) / 2;
    return inView(v) && Math.abs((v.top + v.bottom) / 2 - middle) < 60;
  });
  await shot("long-conversation");
  await press("G");
  await until("G is the last row, at the bottom", async () => {
    const v = await view();
    return inView(v) && Math.abs(v.scrollTop - v.max) <= 2;
  });
  const end = await view();
  check(end.drawn < 3 * TURNS, `only the rows near the window are drawn (${end.drawn})`);
  // After G the conversation follows the reply again.
  await press("i");
  await until("i is the prompt", async () => (await mode()) === "INSERT");
  await press(`one more line${Keys.enter}`);
  await session.waitFor(shows("You said: one more line"), "the new reply", 30_000);
  await until("the conversation followed the new reply", async () => {
    const followed = await js<{ top: number; max: number }>(
      `let box = document.querySelector('[data-keys-pane="conversation"] [data-keys-row]');
       while (box && !(box.scrollHeight > box.clientHeight + 1 &&
                       /(auto|scroll)/.test(getComputedStyle(box).overflowY))) {
         box = box.parentElement;
       }
       return { top: Math.round(box.scrollTop), max: box.scrollHeight - box.clientHeight };`,
    );
    return Math.abs(followed.top - followed.max) <= 2;
  });
  await leavePrompt();
  done("a long conversation: gg G 12G ]] [[ counts Ctrl-d Ctrl-u zz, and G follows the reply");
}
