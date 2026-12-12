// The Vim keys in the desktop app itself (the walk's window, by keys alone): the Keyboard
// settings page is there, the keys a browser keeps for itself reach the page, and the
// shell's own command answers. What each screen's keys do is checked in a browser by
// `keys.ts`; this checks what only the app can show.

import type { Walk } from "./host-steps.ts";
import { check, makeWalk, sleep, testId } from "./keys/walk.ts";
import { Keys } from "./webdriver.ts";

export async function vimKeysInTheApp(walk: Walk, out: string): Promise<void> {
  const s = walk.s();
  const { press, js, until, mode, cursor, command, hash } = makeWalk(s, walk.sb(), out);
  const message = () =>
    js<string>(`return document.querySelector("[data-testid=key-message]")?.textContent ?? "";`);

  await s.run("location.hash = '#/settings/keyboard'");
  await s.waitFor(testId("bottom-line"), "the bottom line");
  await until("Settings has the Keyboard page", async () => {
    return js<boolean>(
      `return document.querySelector('a[aria-current="page"][href="#/settings/keyboard"]') !== null;`,
    );
  });
  await js<null>("document.activeElement?.blur?.(); return null;");
  await until("NORMAL mode", async () => (await mode()) === "NORMAL");

  // Page zoom changes how many CSS pixels fit in the same window.
  const width = () => js<number>("return window.innerWidth;");
  const original = await width();
  await press("+", [Keys.control]);
  await until("Ctrl-+ zooms in", async () => (await width()) < original);
  await press("-", [Keys.control]);
  await until("Ctrl-- zooms back out", async () => (await width()) === original);
  await press("=", [Keys.control]);
  await until("Ctrl-= also zooms in", async () => (await width()) < original);
  await press("0", [Keys.control]);
  await until("Ctrl-0 restores the original zoom", async () => (await width()) === original);

  // Ctrl-f and Ctrl-b: a whole screen, which a browser keeps for itself.
  const scrolled = () =>
    js<number>(`return [...document.querySelectorAll("*")].reduce((a, e) => a + e.scrollTop, 0);`);
  const before = await scrolled();
  await press("f", [Keys.control]);
  await sleep(300);
  const after = await scrolled();
  check(after > before, `Ctrl-f scrolls the key list a screen down (${before} to ${after})`);
  await press("b", [Keys.control]);
  await sleep(300);
  check((await scrolled()) < after, "and Ctrl-b scrolls it back");

  // Ctrl-w, which closes the tab in a browser, moves between panes.
  await press("w", [Keys.control]);
  await press("h");
  await until("Ctrl-w h is the list of pages, on this page's entry", async () => {
    const at = await cursor();
    return at.pane === "settings-pages" && at.row === "keyboard";
  });
  await press("w", [Keys.control]);
  await press("l");
  await until("Ctrl-w l is the page again", async () => (await cursor()).pane === "settings-page");
  // The sidebar is on the right of the main area.
  await press("w", [Keys.control]);
  await press("l");
  await until("Ctrl-w l again is the sidebar", async () => (await cursor()).pane === "sidebar");
  await press("w", [Keys.control]);
  await press("p");
  await until("Ctrl-w p is the pane before", async () => {
    return (await cursor()).pane === "settings-page";
  });

  // The shell's own command: the walk's server is the app's own, so there is none to restart.
  await command("restart");
  await until(":restart says there is no older server", async () => {
    return (await message()).includes("No older server is running");
  });

  // The desktop's settings page: its rows, by keys.
  await command("settings desktop");
  await until(":settings desktop", async () => (await hash()) === "#/settings/desktop");
  await press("j");
  await until("j is on a row of the Desktop page", async () => {
    const at = await cursor();
    return at.pane === "settings-page" && at.row !== null;
  });
  await walk.shot("vim-keys-desktop-settings");
}
