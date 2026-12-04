// The desktop shell's own dialogs from the keyboard (docs/keyboard.md, round 0), as the
// app's dialogs behave: the safe answer has the focus, Tab and Shift+Tab stay inside,
// Escape works from wherever the focus is, the focus goes back where it was on close, and
// the telemetry report's box is a Tab stop while it scrolls. This package has no
// user-event: the keys are dispatched as the browser would, and the dialogs' own handlers
// move the focus.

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
    press("Tab");
    expect(document.activeElement).toBe(cancel);
    await waitFor(() => expect(open.disabled).toBe(false), { timeout: ARM_DELAY_MS * 4 });
    act(() => open.focus());
    press("Tab");
    expect(document.activeElement).toBe(cancel);
    press("Tab", { shiftKey: true });
    expect(document.activeElement).toBe(open);
    // From the panel itself too.
    act(() => dialog.focus());
    press("Tab", { shiftKey: true });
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
    press("Tab");
    const show = within(dialog).getByRole("button", { name: /Show exactly what a report/ });
    expect(document.activeElement).toBe(show);
    press("Tab", { shiftKey: true });
    expect(document.activeElement).toBe(no);

    fireEvent.click(show);
    const report = await within(dialog).findByRole("region", { name: "Report text" });
    expect(report.tagName).toBe("PRE");
    expect(report.tabIndex).toBe(0);
    // The report is now the first stop: Tab from No goes round to it.
    act(() => no.focus());
    press("Tab");
    expect(document.activeElement).toBe(report);

    press("Escape");
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("no"));
    expect(d.received.find((r) => r.method === "telemetry/set")?.params.enabled).toBe(false);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    // What had the focus before is gone or was the page: the main area has it.
    expect(document.activeElement?.tagName).toBe("MAIN");
  });
});
