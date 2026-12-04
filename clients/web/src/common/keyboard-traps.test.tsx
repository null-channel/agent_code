// The review of the keyboard baseline (K0b): Escape goes to the innermost handler before a
// focus trap closes, a trap that is not drawn leaves Tab alone, the focus falls back to the
// trap still open underneath, a dialog that stays mounted watches its body's size, a menu
// at the end of a trap lets Tab move on, and tooltips show for keyboard focus only.
//
// jsdom does no layout and applies no CSS: sizes, `checkVisibility` and `ResizeObserver`
// are stubbed where a fix depends on them, and the keys go through user-event, which moves
// the focus on Tab as a browser does unless the keydown was prevented.

import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Dialog } from "./components/Dialog";
import { Menu } from "./components/Menu";
import { Tooltip } from "./components/Tooltip";
import { useFocusTrap } from "./hooks/focus-trap";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function Main({ children }: { readonly children: React.ReactNode }) {
  return (
    <main data-main-area="" tabIndex={-1}>
      {children}
    </main>
  );
}

const ITEMS = [
  { id: "a", label: "Light", onSelect: () => {} },
  { id: "b", label: "Dark", onSelect: () => {} },
];

function MenuInDialog() {
  const [open, setOpen] = useState(true);
  return (
    <Main>
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title="Settings"
        footer={<Menu label="Theme" items={ITEMS} />}
      >
        <p>Text.</p>
      </Dialog>
    </Main>
  );
}

describe("Escape inside a focus trap", () => {
  it("closes an open menu first, back to its button, and only then the dialog", async () => {
    const user = userEvent.setup();
    render(<MenuInDialog />);
    const trigger = screen.getByRole("button", { name: "Theme" });
    act(() => trigger.focus());
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Light" }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.queryByRole("dialog")).not.toBeNull();
    expect(document.activeElement).toBe(trigger);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("is left to the trap when nothing inside handled it", async () => {
    const user = userEvent.setup();
    render(<MenuInDialog />);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("Tab in a menu at the end of a trap", () => {
  it("moves on round the trap instead of landing on the menu's button", async () => {
    const user = userEvent.setup();
    render(<MenuInDialog />);
    const trigger = screen.getByRole("button", { name: "Theme" });
    act(() => trigger.focus());
    // The button is the dialog's last stop; open at the last item, then Tab.
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Dark" }));
    await user.tab();
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
    // From an item that is not the menu's last, too: Tab counts from the button.
    act(() => trigger.focus());
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Light" }));
    await user.tab();
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
    // Shift+Tab from an item goes back from the button, as Tab does forwards.
    act(() => trigger.focus());
    await user.keyboard("{ArrowDown}");
    await user.tab({ shift: true });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByRole("dialog").contains(document.activeElement)).toBe(true);
    expect(document.activeElement).not.toBe(trigger);
  });
});

function HiddenTrap() {
  const panel = useRef<HTMLDivElement>(null);
  useFocusTrap(true, panel);
  return (
    <>
      <button type="button">Outside one</button>
      {/* The inline style is for user-event's own Tab, which reads computed styles. */}
      <div ref={panel} tabIndex={-1} data-testid="panel" style={{ display: "none" }}>
        <button type="button">Inside</button>
      </div>
      <button type="button">Outside two</button>
    </>
  );
}

function Partly() {
  const panel = useRef<HTMLDivElement>(null);
  useFocusTrap(true, panel);
  // The last button is not drawn: Two is the last stop, and Tab from it must wrap round
  // rather than be left to the browser, which skips the button and leaves the trap.
  return (
    <>
      <div ref={panel} tabIndex={-1}>
        <button type="button">One</button>
        <button type="button">Two</button>
        <button type="button" data-undrawn="" style={{ display: "none" }}>
          Not drawn
        </button>
      </div>
      <button type="button">Outside</button>
    </>
  );
}

describe("a trap whose container is not drawn", () => {
  it("does not hold Tab", async () => {
    // As a drawer hidden by a CSS class at a wider window: the browser says it is not drawn.
    const visible = vi.fn(function (this: Element) {
      return screen.queryByTestId("panel")?.contains(this) !== true;
    });
    Object.defineProperty(Element.prototype, "checkVisibility", {
      value: visible,
      configurable: true,
    });
    try {
      const user = userEvent.setup();
      render(<HiddenTrap />);
      act(() => screen.getByRole("button", { name: "Outside one" }).focus());
      await user.tab();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Outside two" }));
      expect(visible).toHaveBeenCalled();
    } finally {
      Reflect.deleteProperty(Element.prototype, "checkVisibility");
    }
  });

  it("skips elements inside that are not drawn", async () => {
    Object.defineProperty(Element.prototype, "checkVisibility", {
      value: function (this: Element) {
        return !this.hasAttribute("data-undrawn");
      },
      configurable: true,
    });
    try {
      const user = userEvent.setup();
      render(<Partly />);
      act(() => screen.getByRole("button", { name: "Two" }).focus());
      await user.tab();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "One" }));
      await user.tab({ shift: true });
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Two" }));
    } finally {
      Reflect.deleteProperty(Element.prototype, "checkVisibility");
    }
  });
});

function Stacked() {
  const [outer, setOuter] = useState(true);
  const [inner, setInner] = useState(false);
  const [trusted, setTrusted] = useState(false);
  return (
    <Main>
      <Dialog open={outer} onClose={() => setOuter(false)} title="New session">
        <input aria-label="Prompt" />
        {!trusted ? (
          <button type="button" onClick={() => setInner(true)}>
            Review and trust
          </button>
        ) : null}
      </Dialog>
      <Dialog
        open={inner}
        onClose={() => setInner(false)}
        title="Trust"
        footer={
          <button
            type="button"
            onClick={() => {
              setTrusted(true);
              setInner(false);
            }}
          >
            Trust
          </button>
        }
      />
    </Main>
  );
}

describe("stacked traps", () => {
  it("give the focus to the trap still open when the opener has gone", async () => {
    const user = userEvent.setup();
    render(<Stacked />);
    const review = screen.getByRole("button", { name: "Review and trust" });
    act(() => review.focus());
    await user.keyboard("{Enter}");
    expect(screen.getByRole("dialog", { name: "Trust" })).toBeTruthy();
    act(() => screen.getByRole("button", { name: "Trust" }).focus());
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog", { name: "Trust" })).toBeNull();
    expect(screen.getByRole("dialog", { name: "New session" })).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Prompt" }));
  });
});

/** A `ResizeObserver` the test triggers by hand. */
class FakeResizeObserver {
  static all: FakeResizeObserver[] = [];
  readonly targets = new Set<Element>();
  constructor(readonly callback: () => void) {
    FakeResizeObserver.all.push(this);
  }
  observe(el: Element) {
    this.targets.add(el);
  }
  unobserve(el: Element) {
    this.targets.delete(el);
  }
  disconnect() {
    this.targets.clear();
  }
  static resize(el: Element) {
    for (const o of FakeResizeObserver.all) if (o.targets.has(el)) o.callback();
  }
}

function MountedDialog() {
  const [open, setOpen] = useState(false);
  return (
    <Main>
      <button type="button" onClick={() => setOpen(true)}>
        Open
      </button>
      <Dialog open={open} onClose={() => setOpen(false)} title="Long">
        <p>Text.</p>
      </Dialog>
    </Main>
  );
}

describe("a dialog that stays mounted while closed", () => {
  it("watches its body's size once open, so a resize makes it a named Tab stop", async () => {
    FakeResizeObserver.all = [];
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    let big = false;
    vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return big && this.hasAttribute("data-dialog-body") ? 1000 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.hasAttribute("data-dialog-body") ? 100 : 0;
    });
    const user = userEvent.setup();
    render(<MountedDialog />);
    await user.click(screen.getByRole("button", { name: "Open" }));
    const body = document.querySelector<HTMLElement>("[data-dialog-body]") as HTMLElement;
    expect(body.tabIndex).toBe(-1);
    expect(body.hasAttribute("role")).toBe(false);
    // The window gets smaller: the body now scrolls, and only its observer can tell.
    big = true;
    act(() => FakeResizeObserver.resize(body));
    expect(body.tabIndex).toBe(0);
    expect(screen.getByRole("region", { name: "Long: contents" })).toBe(body);
    // Closed and opened again: the new body is watched, the old one no longer.
    await user.keyboard("{Escape}");
    expect(FakeResizeObserver.all.some((o) => o.targets.has(body))).toBe(false);
    big = false;
    await user.click(screen.getByRole("button", { name: "Open" }));
    const again = document.querySelector<HTMLElement>("[data-dialog-body]") as HTMLElement;
    expect(again.tabIndex).toBe(-1);
    big = true;
    act(() => FakeResizeObserver.resize(again));
    expect(again.tabIndex).toBe(0);
  });
});

describe("Tooltip", () => {
  it("shows for keyboard focus, not for a click that focuses its control", async () => {
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Before</button>
        <Tooltip text="/home/me/webapp" focusOnly>
          <a href="#/p/1">webapp</a>
        </Tooltip>
      </>,
    );
    const link = screen.getByRole("link", { name: "webapp" });
    const tip = screen.getByRole("tooltip", { hidden: true });
    await user.click(link);
    expect(document.activeElement).toBe(link);
    expect(tip.hidden).toBe(true);
    await user.tab({ shift: true });
    await user.tab();
    expect(document.activeElement).toBe(link);
    expect(tip.hidden).toBe(false);
  });

  it("stays while its control has keyboard focus and the pointer leaves", async () => {
    const user = userEvent.setup();
    render(
      <Tooltip text="Interrupt and send this now">
        <button type="button">Steer</button>
      </Tooltip>,
    );
    const button = screen.getByRole("button", { name: "Steer" });
    await user.tab();
    expect(screen.getByRole("tooltip").hidden).toBe(false);
    await user.hover(button);
    await user.unhover(button);
    expect(screen.getByRole("tooltip").hidden).toBe(false);
    await user.tab();
    expect(screen.getByRole("tooltip", { hidden: true }).hidden).toBe(true);
    // Hover alone still shows it, and leaving hides it.
    await user.hover(button);
    expect(screen.getByRole("tooltip").hidden).toBe(false);
    await user.unhover(button);
    expect(screen.getByRole("tooltip", { hidden: true }).hidden).toBe(true);
  });

  it("floats over the page, placed from its control and kept inside the window", async () => {
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.tagName === "A"
        ? DOMRect.fromRect({ x: 980, y: 300, width: 40, height: 20 })
        : DOMRect.fromRect({ x: 0, y: 0, width: 0, height: 0 });
    });
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.getAttribute("role") === "tooltip" ? 200 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.getAttribute("role") === "tooltip" ? 30 : 0;
    });
    const user = userEvent.setup();
    render(
      <div style={{ overflowY: "auto" }}>
        <Tooltip text="/a/very/long/path" focusOnly floating side="bottom" align="start">
          <a href="#/p/1">webapp</a>
        </Tooltip>
      </div>,
    );
    await user.tab();
    const tip = screen.getByRole("tooltip");
    // Not inside the scrolling box's layout: fixed to the window.
    expect(tip.className).toContain("fixed");
    expect(tip.className).not.toContain("absolute");
    const vw = window.innerWidth;
    expect(tip.style.top).toBe(`${300 + 20 + 4}px`);
    // From the link's left edge, pulled in so its right edge stays inside the window.
    expect(Number.parseFloat(tip.style.left)).toBe(vw - 8 - 200);
    expect(tip.style.maxWidth).toBe(`${vw - 16}px`);
  });
});
