// The engine's own keys: the bottom line, going to a screen, the command line, scrolling,
// the help, hint mode; and at the walk's end the theme and the switch.

import { Keys } from "../webdriver.ts";
import { check, sleep, TAB, testId, type Walk } from "./walk.ts";

/** The bottom line, `g,` `gu` `Ctrl-o`, the command line, scrolling, `?`, `f`. */
export async function engineSteps(w: Walk): Promise<void> {
  const { shot, press, js, hash, mode, until, done, session } = w;

  await session.waitFor(testId("bottom-line"), "the bottom line");
  await until("NORMAL once nothing is typed into", async () => (await mode()) === "NORMAL");
  const layout = await js<{ bottom: number; height: number; inner: number; page: number }>(
    `const r = document.querySelector("[data-testid=bottom-line]").getBoundingClientRect();
     return { bottom: Math.round(r.bottom), height: Math.round(r.height),
              inner: window.innerHeight, page: document.documentElement.scrollHeight };`,
  );
  check(layout.height === 24, `the bottom line is one thin line (${layout.height}px)`);
  check(
    Math.abs(layout.bottom - layout.inner) <= 1,
    `it is at the window's bottom edge (${layout.bottom} of ${layout.inner})`,
  );
  check(layout.page <= layout.inner, `the page does not scroll (${layout.page})`);
  await shot("bottom-line");
  done("the bottom line: one line at the bottom of the window, NORMAL");

  const start = await hash();
  await press("g,");
  await until("g, opens Settings", async () => (await hash()).startsWith("#/settings"));
  await press("o", [Keys.control]);
  await until("Ctrl-o goes back", async () => (await hash()) === start);
  await press("gu");
  await until("gu opens Usage", async () => (await hash()).startsWith("#/usage"));
  done("g, and gu go to Settings and Usage, Ctrl-o goes back");

  await press(":");
  await session.waitFor(testId("command-line"), "the command line");
  await press(`sett${TAB}`);
  const completed = await js<string>(
    `return document.querySelector("[data-testid=command-line]").value;`,
  );
  check(completed.startsWith("settings"), `Tab completes the name (${completed})`);
  await press(`key${TAB}`);
  const argument = await js<string>(
    `return document.querySelector("[data-testid=command-line]").value;`,
  );
  check(/^settings keyboard\s*$/.test(argument), `and the argument (${argument})`);
  await shot("command-line");
  await press(Keys.enter);
  await until(":settings keyboard", async () => (await hash()) === "#/settings/keyboard");
  await until("the command line closed", async () => (await mode()) === "NORMAL");
  done("the command line: Tab completes a name and its argument, Enter runs it");

  const scrolled = () =>
    js<number>(`return [...document.querySelectorAll("*")].reduce((a, e) => a + e.scrollTop, 0);`);
  const before = await scrolled();
  await press("d", [Keys.control]);
  await sleep(300);
  const after = await scrolled();
  check(after > before, `Ctrl-d scrolls the key list (${before} to ${after})`);
  await press("u", [Keys.control]);
  await sleep(300);
  check((await scrolled()) < after, "and Ctrl-u scrolls back");
  done("Ctrl-d and Ctrl-u scroll a page that has no rows");

  await press("?");
  await session.waitFor("//*[@role='dialog'][@aria-modal='true']", "the help");
  await shot("help");
  await press(Keys.escape);
  await until("Esc closes the help", async () => {
    return (await session.find("//*[@role='dialog'][@aria-modal='true']")) === null;
  });
  done("? opens the help, Esc closes it");

  await press("f");
  await session.waitFor(testId("hint-layer"), "the hint labels");
  const hints = await js<number>(`return document.querySelectorAll("[data-hint-label]").length;`);
  check(hints > 3, `hint mode labels what is on screen (${hints})`);
  check((await mode()) === "HINT", "the mode is HINT");
  await shot("hints");
  // The label drawn on the sidebar's Usage entry: the one nearest its top left corner.
  const label = await js<string>(
    `const target = [...document.querySelectorAll("a, button")]
       .find((e) => e.textContent.trim() === "Usage");
     const at = target.getBoundingClientRect();
     let best = null;
     for (const el of document.querySelectorAll("[data-hint-label]")) {
       const r = el.getBoundingClientRect();
       const d = Math.hypot(r.left - at.left, r.top - at.top);
       if (best === null || d < best.d) best = { d, label: el.getAttribute("data-hint-label") };
     }
     return best.label;`,
  );
  await press(label);
  await until(`the label ${label} opens Usage`, async () => (await hash()).startsWith("#/usage"));
  check((await session.find(testId("hint-layer"))) === null, "the labels are gone");
  await press("f");
  await session.waitFor(testId("hint-layer"), "the hint labels again");
  await press(Keys.escape);
  await until("Esc leaves hint mode", async () => (await mode()) === "NORMAL");
  done("f labels the controls, a label activates one, Esc cancels");
}

/** `:theme`, an unknown command, and the switch off and on (it ends on the usage page). */
export async function lastSteps(w: Walk): Promise<void> {
  const { shot, press, js, hash, until, done, session } = w;
  await press(":");
  await press(`theme dark${Keys.enter}`);
  await until(":theme dark", async () => {
    return (await js<string>("return document.documentElement.dataset.theme;")) === "dark";
  });
  await shot("dark");
  await press(":");
  await press(`theme light${Keys.enter}`);
  await until(":theme light", async () => {
    return (await js<string>("return document.documentElement.dataset.theme;")) === "light";
  });
  await press(":");
  await press(`nosuchcommand${Keys.enter}`);
  await until("an unknown command says so", async () => {
    const said = await js<string>(
      `return document.querySelector("[data-testid=key-message]")?.textContent ?? "";`,
    );
    return said.includes("nosuchcommand");
  });
  done(":theme switches the theme; an unknown command says so in the bottom line");

  // The switch: off means no bottom line and no single-key command.
  await press(":");
  await press(`settings keyboard${Keys.enter}`);
  await until("Settings > Keyboard", async () => (await hash()) === "#/settings/keyboard");
  await js<null>(
    `document.evaluate("//label[normalize-space()='Vim keys']", document, null, 9, null)
       .singleNodeValue.control.focus(); return null;`,
  );
  await press(" ");
  await until("the bottom line is gone", async () => {
    return (await session.find(testId("bottom-line"))) === null;
  });
  await press("gu");
  await sleep(300);
  check((await hash()) === "#/settings/keyboard", "gu does nothing with the keys off");
  await shot("off");
  await press(" ");
  await session.waitFor(testId("bottom-line"), "the bottom line again");
  await js<null>("document.activeElement.blur(); return null;");
  await press("gu");
  await until("gu works again", async () => (await hash()).startsWith("#/usage"));
  done("the switch: off removes the bottom line and the keys, on brings them back");
}
