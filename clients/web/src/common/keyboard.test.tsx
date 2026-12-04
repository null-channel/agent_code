// The shared pieces from the keyboard alone (docs/keyboard.md, round 0): dialogs (initial
// focus, a body the arrow keys scroll, a Tab trap that holds from anywhere, Escape and input
// methods, where the focus goes on close), menus (arrows open, Tab closes, choosing returns
// to the button), boxes that scroll, and hints shown on focus.

import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Dialog } from "./components/Dialog";
import { Menu } from "./components/Menu";
import { ScrollArea } from "./components/ScrollArea";
import { Tooltip } from "./components/Tooltip";

/** Makes elements matching `match` report content larger than themselves. */
function overflowing(match: (el: HTMLElement) => boolean) {
  const size = (big: number) =>
    function (this: HTMLElement) {
      return match(this) ? big : 0;
    };
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(size(1000));
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(size(100));
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(size(0));
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(size(0));
}

afterEach(() => {
  vi.restoreAllMocks();
});

function Main({ children }: { readonly children: React.ReactNode }) {
  return (
    <main data-main-area="" tabIndex={-1}>
      {children}
    </main>
  );
}

function NoFieldDialog({ hiddenButton }: { readonly hiddenButton?: boolean }) {
  const [open, setOpen] = useState(false);
  const [opener, setOpener] = useState(true);
  return (
    <Main>
      <button type="button">Before</button>
      {opener ? (
        <button type="button" onClick={() => setOpen(true)}>
          Open
        </button>
      ) : null}
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title="Read me"
        footer={
          <>
            <button type="button" onClick={() => setOpener(false)}>
              Drop the opener
            </button>
            <button type="button" onClick={() => setOpen(false)}>
              Done
            </button>
          </>
        }
      >
        <p>Long text.</p>
        <div hidden={hiddenButton !== true ? undefined : true}>
          <button type="button">Hidden</button>
        </div>
      </Dialog>
      <button type="button">After</button>
    </Main>
  );
}

describe("Dialog from the keyboard", () => {
  it("starts on the body when there is no field, and Tab never leaves it", async () => {
    const user = userEvent.setup();
    render(<NoFieldDialog hiddenButton />);
    await user.tab();
    await user.tab();
    await user.keyboard("{Enter}");
    const dialog = screen.getByRole("dialog", { name: "Read me" });
    const body = dialog.querySelector<HTMLElement>("[data-dialog-body]");
    expect(document.activeElement).toBe(body);
    // A body that fits is no landmark: it is a named region only while it scrolls (below).
    expect(body?.hasAttribute("role")).toBe(false);
    expect(body?.hasAttribute("aria-label")).toBe(false);
    // Shift+Tab from the body: to the close button above it, not to the page behind.
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Done" }));
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
    // The button in a hidden container is skipped.
    await user.tab();
    expect(document.activeElement?.textContent).toBe("Drop the opener");
    for (let i = 0; i < 6; i++) {
      await user.tab();
      expect(dialog.contains(document.activeElement)).toBe(true);
    }
  });

  it("holds the Tab trap from the panel itself too", async () => {
    const user = userEvent.setup();
    render(<NoFieldDialog />);
    await user.tab();
    await user.tab();
    await user.keyboard("{Enter}");
    const dialog = screen.getByRole("dialog");
    dialog.focus();
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Done" }));
    dialog.focus();
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
  });

  it("makes a body that scrolls a Tab stop, and More below moves the focus into it", async () => {
    overflowing((el) => el.hasAttribute("data-dialog-body"));
    const user = userEvent.setup();
    render(<NoFieldDialog />);
    await user.tab();
    await user.tab();
    await user.keyboard("{Enter}");
    const body = document.querySelector<HTMLElement>("[data-dialog-body]");
    expect(body?.tabIndex).toBe(0);
    expect(body?.getAttribute("role")).toBe("region");
    expect(body?.getAttribute("aria-label")).toBe("Read me: contents");
    expect(document.activeElement).toBe(body);
    const more = screen.getByTestId("dialog-more-below");
    more.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(body);
  });

  it("does not close on an Escape that ends an input method's composition", async () => {
    const user = userEvent.setup();
    render(<NoFieldDialog />);
    await user.tab();
    await user.tab();
    await user.keyboard("{Enter}");
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape", isComposing: true });
    expect(screen.queryByRole("dialog")).not.toBeNull();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Open" }));
  });

  it("returns the focus to the main area when the opener has gone", async () => {
    const user = userEvent.setup();
    render(<NoFieldDialog />);
    await user.tab();
    await user.tab();
    await user.keyboard("{Enter}");
    screen.getByRole("button", { name: "Drop the opener" }).focus();
    await user.keyboard("{Enter}");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("main"));
  });

  it("focuses a button marked data-autofocus first", async () => {
    render(
      <Dialog
        open
        onClose={() => {}}
        title="Sure?"
        footer={
          <>
            <button type="button" data-autofocus="">
              Cancel
            </button>
            <button type="button">Delete</button>
          </>
        }
      >
        <input aria-label="Field" />
      </Dialog>,
    );
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
  });
});

function MenuHarness() {
  const [dialog, setDialog] = useState(false);
  const [picked, setPicked] = useState("");
  return (
    <>
      <Menu
        label="Actions"
        items={[
          { id: "a", label: "First", onSelect: () => setPicked("first") },
          { id: "b", label: "Second", onSelect: () => setPicked("second") },
          { id: "c", label: "Open a dialog", onSelect: () => setDialog(true) },
        ]}
      />
      <button type="button">Next</button>
      <p>{picked}</p>
      <Dialog open={dialog} onClose={() => setDialog(false)} title="From the menu" />
    </>
  );
}

describe("Menu from the keyboard", () => {
  it("opens on the down arrow at the first item, and on the up arrow at the last", async () => {
    const user = userEvent.setup();
    render(<MenuHarness />);
    await user.tab();
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "First" }));
    await user.keyboard("{Escape}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Actions" }));
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Open a dialog" }));
  });

  it("closes on Tab and lets the focus move on", async () => {
    const user = userEvent.setup();
    render(<MenuHarness />);
    await user.tab();
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Second" }));
    await user.tab();
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Next" }));
  });

  it("returns the focus to its button after a choice, and after the dialog a choice opened", async () => {
    const user = userEvent.setup();
    render(<MenuHarness />);
    const trigger = screen.getByRole("button", { name: "Actions" });
    await user.tab();
    await user.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    expect(screen.getByText("second")).toBeTruthy();
    expect(document.activeElement).toBe(trigger);
    await user.keyboard("{ArrowUp}{Enter}");
    expect(screen.getByRole("dialog", { name: "From the menu" })).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(document.activeElement).toBe(trigger);
  });
});

describe("ScrollArea", () => {
  it("adds no Tab stop while its content fits", async () => {
    const user = userEvent.setup();
    render(
      <>
        <ScrollArea as="pre" label="Output">
          short
        </ScrollArea>
        <button type="button">After</button>
      </>,
    );
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "After" }));
  });

  it("is a named Tab stop while its content overflows", async () => {
    overflowing((el) => el.tagName === "PRE");
    const user = userEvent.setup();
    render(
      <ScrollArea as="pre" label="Output">
        long
      </ScrollArea>,
    );
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Output" }));
    expect(document.activeElement?.tagName).toBe("PRE");
  });
});

describe("Tooltip", () => {
  it("shows its text on keyboard focus, also when hover is left to a title", async () => {
    const user = userEvent.setup();
    render(
      <>
        <Tooltip text="What it does">
          <button type="button">Do</button>
        </Tooltip>
        <Tooltip text="The full date" focusOnly>
          <a href="#/x">The changelog</a>
        </Tooltip>
      </>,
    );
    const tips = screen.getAllByRole("tooltip", { hidden: true });
    expect(tips.every((t) => t.hidden)).toBe(true);
    await user.tab();
    expect(screen.getByRole("tooltip").textContent).toBe("What it does");
    expect(screen.getByRole("button", { name: "Do" }).getAttribute("aria-describedby")).toBe(
      screen.getByRole("tooltip").id,
    );
    await user.tab();
    expect(screen.getByRole("tooltip").textContent).toBe("The full date");
  });
});
