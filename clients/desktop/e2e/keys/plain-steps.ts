// The prompt editor for someone who never presses Esc (docs/keyboard.md 8): it must be the
// text box it replaced. A click puts the caret in it in INSERT, and the keys every text box
// has (select all, typing over a selection, undo, Shift+Home, copy) do what they always did
// and never change the mode. This is the walk's one pointer click.

import { SESSION_PROMPT } from "../prompt.ts";
import { Keys } from "../webdriver.ts";
import { check, sleep, type Walk } from "./walk.ts";

/** WebDriver's code points for keys the walk's `Keys` does not name. */
const BACKSPACE = "";
const END = "";
const HOME = "";

export async function plainTypingSteps(w: Walk): Promise<void> {
  const { press, mode, until, done, session, inPrompt, promptText, toNormal } = w;
  const text = async (want: string, what: string) => {
    await until(`${what}: "${want}"`, async () => (await promptText()) === want);
  };
  const stillTyping = async (what: string) => {
    check((await mode()) === "INSERT" && (await inPrompt()), `${what}: still INSERT`);
  };

  // The prompt's NORMAL mode was the last one used; a click is INSERT all the same.
  await press("i");
  await press(Keys.escape);
  await until("the prompt's NORMAL mode", async () => {
    return (await mode()) === "NORMAL" && (await inPrompt());
  });
  await toNormal();
  await session.click(await session.waitFor(SESSION_PROMPT, "the prompt"));
  await until("a click puts the caret in the prompt, in INSERT", async () => {
    return (await mode()) === "INSERT" && (await inPrompt());
  });
  await press("hello world");
  await text("hello world", "typed after the click");

  // Select all and type over it; undo brings the text back. The pause ends the undo step.
  await sleep(700);
  await press("a", [Keys.control]);
  await press("x");
  await text("x", "Ctrl-a and a letter replace the text");
  await stillTyping("after Ctrl-a");
  await press("z", [Keys.control]);
  await text("hello world", "Ctrl-z undoes it");
  await stillTyping("after Ctrl-z");

  // A selection made with Shift is typed over, as in a text box.
  await press(END);
  await press(HOME, [Keys.shift]);
  await stillTyping("after Shift+Home");
  await press("y");
  await text("y", "Shift+Home and a letter replace the line");

  // Copying a selection changes neither the text nor the mode.
  await press("a", [Keys.control]);
  await press("c", [Keys.control]);
  await sleep(300);
  await stillTyping("after Ctrl-c on a selection");
  await press(END);
  await press("z");
  await text("yz", "typing goes on after the copy");

  await press("a", [Keys.control]);
  await press(BACKSPACE);
  await text("", "Ctrl-a and Backspace empty the box");
  await stillTyping("after emptying the box");
  await toNormal();
  done("the prompt for someone who never presses Esc: click, select all, undo, copy");
}
