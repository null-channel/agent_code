// The mode store, alone: NORMAL and INSERT follow the caret and input methods; COMMAND and
// HINT are set by the engine and win over both.

import { afterEach, describe, expect, it } from "vitest";
import { deriveMode, ModeStore } from "./mode";

afterEach(() => {
  document.body.innerHTML = "";
});

function el(html: string): HTMLElement {
  const box = document.createElement("div");
  box.innerHTML = html;
  document.body.append(box);
  return box.firstElementChild as HTMLElement;
}

describe("deriveMode", () => {
  const base = { active: null, composing: false, command: false, hint: false };

  it("is INSERT in a text field, editable content, or while composing", () => {
    expect(deriveMode({ ...base, active: el("<input>") })).toBe("INSERT");
    expect(deriveMode({ ...base, active: el('<input type="search">') })).toBe("INSERT");
    expect(deriveMode({ ...base, active: el("<textarea></textarea>") })).toBe("INSERT");
    expect(deriveMode({ ...base, composing: true })).toBe("INSERT");
  });

  it("is NORMAL on buttons, checkboxes, selects and rows", () => {
    expect(deriveMode({ ...base, active: el("<button>x</button>") })).toBe("NORMAL");
    expect(deriveMode({ ...base, active: el('<input type="checkbox">') })).toBe("NORMAL");
    expect(deriveMode({ ...base, active: el("<select><option>a</option></select>") })).toBe(
      "NORMAL",
    );
    expect(deriveMode({ ...base, active: el('<div tabindex="-1">row</div>') })).toBe("NORMAL");
    expect(deriveMode(base)).toBe("NORMAL");
  });

  it("puts HINT and COMMAND first", () => {
    const field = el("<input>");
    expect(deriveMode({ ...base, active: field, command: true })).toBe("COMMAND");
    expect(deriveMode({ ...base, active: field, command: true, hint: true })).toBe("HINT");
  });
});

describe("ModeStore", () => {
  it("follows the focus and an input method", async () => {
    const store = new ModeStore();
    const off = store.attach(window);
    const field = el("<input>");
    const button = el("<button>b</button>");
    field.focus();
    await Promise.resolve();
    expect(store.getSnapshot()).toBe("INSERT");
    button.focus();
    await Promise.resolve();
    expect(store.getSnapshot()).toBe("NORMAL");
    button.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    expect(store.getSnapshot()).toBe("INSERT");
    expect(store.isComposing()).toBe(true);
    button.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
    expect(store.getSnapshot()).toBe("NORMAL");
    store.setCommand(true);
    expect(store.getSnapshot()).toBe("COMMAND");
    store.setCommand(false);
    store.setHint(true);
    expect(store.getSnapshot()).toBe("HINT");
    off();
  });
});
