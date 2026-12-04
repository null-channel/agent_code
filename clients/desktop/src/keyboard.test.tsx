// The desktop shell's own dialogs from the keyboard (docs/keyboard.md, round 0), as the
// app's dialogs behave: the safe answer has the focus, Tab and Shift+Tab stay inside,
// Escape works from wherever the focus is, the focus goes back where it was on close, and
// the telemetry report's box is a Tab stop while it scrolls. This package has no
// user-event: the keys are dispatched as the browser would, and `tab` then does what a
// browser does with a Tab nobody prevented (moves the focus on through the whole page), so
// only a working trap keeps the focus inside.

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ARM_DELAY_MS, LinkConfirm, LinkOpener } from "./links";
import { TELEMETRY_ASKED_KEY } from "./telemetry";
import { desktop, INFO, start, stop } from "./test/desktop";
import { FakeHost } from "./test/fake-host";

afterEach(() => {
  stop();
  vi.restoreAllMocks();
});

function press(key: string, options: { shiftKey?: boolean } = {}): void {
  fireEvent.keyDown(document.activeElement ?? document.body, { key, ...options });
}

const TABBABLE = "a[href], button, input, select, textarea, [tabindex]";

/**
 * Tab as a browser handles it: the keydown, then, unless a handler prevented it, the focus
 * moves to the next element of the page's Tab order (the previous with Shift), wrapping.
 */
function tab(options: { shiftKey?: boolean } = {}): void {
  const from = document.activeElement ?? document.body;
  if (!fireEvent.keyDown(from, { key: "Tab", ...options })) return;
  const now = document.activeElement ?? document.body;
  const order = Array.from(document.querySelectorAll<HTMLElement>(TABBABLE)).filter(
    (el) => el.tabIndex >= 0 && !(el as HTMLButtonElement).disabled && el !== now,
  );
  const follows = (el: HTMLElement) =>
    (now.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
  const next =
    options.shiftKey === true
      ? (order.filter((el) => !follows(el)).pop() ?? order[order.length - 1])
      : (order.find(follows) ?? order[0]);
  act(() => next?.focus());
}

const evil = "https://xn--pple-43d.example/login";

function linkShell() {
  const host = new FakeHost();
  host.on("open_link", () => ({
    kind: "confirm",
    url: evil,
    host: "xn--pple-43d.example",
    reasons: ["text_differs"],
  }));
  const opener = new LinkOpener(host);
  render(
    <>
      <button type="button">Before</button>
      <LinkConfirm opener={opener} />
    </>,
  );
  const before = screen.getByRole("button", { name: "Before" });
  act(() => before.focus());
  return { opener, before };
}

describe("the link dialog", () => {
  it("keeps Tab inside, closes on Escape from anywhere, and gives the focus back", async () => {
    const { opener, before } = linkShell();
    opener.open({ url: evil, text: "the docs" });
    const dialog = await screen.findByRole("dialog");
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    const open = within(dialog).getByRole("button", { name: "Open" }) as HTMLButtonElement;
    expect(document.activeElement).toBe(cancel);
    // Open is not armed yet: Tab stays on Cancel.
    tab();
    expect(document.activeElement).toBe(cancel);
    await waitFor(() => expect(open.disabled).toBe(false), { timeout: ARM_DELAY_MS * 4 });
    act(() => open.focus());
    tab();
    expect(document.activeElement).toBe(cancel);
    tab({ shiftKey: true });
    expect(document.activeElement).toBe(open);
    // From the panel itself too.
    act(() => dialog.focus());
    tab({ shiftKey: true });
    expect(document.activeElement).toBe(open);
    press("Escape");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(before);
  });
});

describe("the telemetry question", () => {
  it("keeps Tab inside, answers No on Escape from anywhere, and scrolls the report", async () => {
    vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.tagName === "PRE" ? 900 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.tagName === "PRE" ? 200 : 0;
    });
    const d = desktop(INFO, { telemetry: { detail: { prompted: false, forced_off: false } } });
    await start(d);
    const dialog = await screen.findByRole("dialog", { name: "Send anonymous usage counts?" });
    const no = within(dialog).getByRole("button", { name: "No" });
    await waitFor(() => expect(document.activeElement).toBe(no));
    // No is the last stop: Tab goes round to the first, Shift+Tab back.
    tab();
    const show = within(dialog).getByRole("button", { name: /Show exactly what a report/ });
    expect(document.activeElement).toBe(show);
    tab({ shiftKey: true });
    expect(document.activeElement).toBe(no);

    fireEvent.click(show);
    const report = await within(dialog).findByRole("region", { name: "Report text" });
    expect(report.tagName).toBe("PRE");
    expect(report.tabIndex).toBe(0);
    // The report is now the first stop: Tab from No goes round to it.
    act(() => no.focus());
    tab();
    expect(document.activeElement).toBe(report);

    press("Escape");
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("no"));
    expect(d.received.find((r) => r.method === "telemetry/set")?.params.enabled).toBe(false);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    // What had the focus before is gone or was the page: the main area has it.
    expect(document.activeElement?.tagName).toBe("MAIN");
  });

  it("ignores Escape while an answer is being sent", async () => {
    const d = desktop(INFO, {
      telemetry: { detail: { prompted: false, forced_off: false } },
      hold: ["telemetry/set"],
    });
    await start(d);
    const dialog = await screen.findByRole("dialog", { name: "Send anonymous usage counts?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Yes, send them" }));
    await waitFor(() =>
      expect(
        (within(dialog).getByRole("button", { name: "No" }) as HTMLButtonElement).disabled,
      ).toBe(true),
    );
    // Escape would answer No; while Yes is on its way it does nothing.
    press("Escape");
    press("Escape");
    const sets = () => d.received.filter((r) => r.method === "telemetry/set");
    expect(sets()).toHaveLength(1);
    expect(sets()[0]?.params.enabled).toBe(true);
    expect(screen.getByRole("dialog")).toBe(dialog);
    d.release();
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("yes"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sets()).toHaveLength(1);
  });
});
