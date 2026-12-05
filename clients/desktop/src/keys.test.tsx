// The desktop shell's own screens under the Vim keys (docs/keyboard.md 3.9 and 4): the
// Desktop settings page's rows, the link dialog (its half-second wait included), the
// telemetry question, the older-server notice and `:restart`, and the engine knowing it is
// in the desktop app. Keys are dispatched as the browser would (this package has no
// user-event); the engine listens on the window.

import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NOTIFICATIONS_KEY } from "./context";
import { ARM_DELAY_MS } from "./links";
import { TELEMETRY_ASKED_KEY } from "./telemetry";
import { desktop, INFO, start, stop } from "./test/desktop";

afterEach(() => {
  stop();
  vi.restoreAllMocks();
});

const active = () => document.activeElement as HTMLElement;
const activeRow = () => active().getAttribute("data-keys-row");

/** One key press on what has the focus; false when something took it (preventDefault). */
function press(key: string, mods: { ctrlKey?: boolean; shiftKey?: boolean } = {}): boolean {
  return fireEvent.keyDown(active() ?? document.body, { key, ...mods });
}

/** Plain characters, one key each. */
function type(keys: string): void {
  for (const k of keys) press(k);
}

/** A `:` command typed and run. */
async function command(line: string): Promise<void> {
  press(":");
  const input = await screen.findByRole("textbox", { name: "Command" });
  fireEvent.change(input, { target: { value: line } });
  fireEvent.keyDown(input, { key: "Enter" });
}

const message = () => screen.queryByTestId("key-message")?.textContent ?? "";

/** The labels hint mode put up, by the element each one would activate. */
function hintedElements(booted: Awaited<ReturnType<typeof start>>): HTMLElement[] {
  return booted.services.keys.ui.getSnapshot().hint?.targets.map((t) => t.el) ?? [];
}

function hintLabelOf(booted: Awaited<ReturnType<typeof start>>, el: HTMLElement): string {
  const t = booted.services.keys.ui.getSnapshot().hint?.targets.find((x) => x.el === el);
  if (t === undefined) throw new Error("not hinted");
  return t.label;
}

async function boot(hash: string, d = desktop()) {
  window.location.hash = hash;
  const booted = await start(d);
  return { d, booted };
}

async function ready(): Promise<void> {
  await screen.findByTestId("bottom-line");
  act(() => screen.getByRole("main").focus());
}

describe("Settings > Desktop", () => {
  it("j k go from row to row, Space and Enter act on the checkbox, h goes to the list", async () => {
    const { d } = await boot("#/settings/desktop");
    await screen.findByRole("checkbox");
    await ready();
    // The keys act on the page from the start.
    type("j");
    expect(activeRow()).toBe("socket");
    type("j");
    expect(activeRow()).toBe("program");
    type("j");
    expect(activeRow()).toBe("notifications");
    const box = screen.getByRole("checkbox") as HTMLInputElement;
    expect(box.checked).toBe(true);
    press(" ");
    expect(box.checked).toBe(false);
    await waitFor(() => expect(d.saved.settings[NOTIFICATIONS_KEY]).toBe("off"));
    press("Enter");
    expect(box.checked).toBe(true);
    // The cursor stays on the row, never in the control.
    expect(activeRow()).toBe("notifications");
    type("j");
    expect(activeRow()).toBe("data-dir");
    type("gg");
    expect(activeRow()).toBe("socket");
    type("h");
    expect(activeRow()).toBe("desktop");
    type("l");
    expect(activeRow()).toBe("socket");
  });

  it("yy copies the path of the row, not the sentence around it", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    await boot("#/settings/desktop");
    await screen.findByRole("checkbox");
    await ready();
    type("jyy");
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(INFO.socket));
    vi.unstubAllGlobals();
  });

  it("with the Vim keys off the page is as before: no rows to move over", async () => {
    await boot(
      "#/settings/desktop",
      desktop(INFO, { settings: { "agentcode.web.keys.enabled": "off" } }),
    );
    const box = await screen.findByRole("checkbox");
    const main = screen.getByRole("main");
    act(() => main.focus());
    expect(screen.queryByTestId("bottom-line")).toBeNull();
    expect(press("j")).toBe(true);
    expect(active()).toBe(main);
    for (const row of document.querySelectorAll("[data-keys-row]")) {
      expect(row.hasAttribute("tabindex")).toBe(false);
    }
    expect((box as HTMLInputElement).checked).toBe(true);
  });

  it("is the desktop app to the engine: Ctrl-f and the Ctrl-w keys are taken", async () => {
    await boot("#/settings/desktop");
    await screen.findByRole("checkbox");
    await ready();
    type("j");
    expect(activeRow()).toBe("socket");
    // Taken by the engine (prevented), where a browser would keep them.
    expect(press("f", { ctrlKey: true })).toBe(false);
    expect(press("b", { ctrlKey: true })).toBe(false);
    expect(press("w", { ctrlKey: true })).toBe(false);
    type("h");
    expect(activeRow()).toBe("desktop");
    press("w", { ctrlKey: true });
    type("l");
    expect(activeRow()).toBe("socket");
  });

  it("has Settings > Keyboard, which lists :restart and switches the keys off", async () => {
    const { d } = await boot("#/settings/keyboard");
    const list = await screen.findByTestId("key-list");
    expect(within(list).getByText("Desktop app")).toBeTruthy();
    expect(list.textContent).toContain(":restart");
    const pages = screen.getByRole("navigation", { name: "Settings" });
    expect(within(pages).getByText("Keyboard")).toBeTruthy();
    fireEvent.click(screen.getByTestId("keys-enabled"));
    await waitFor(() => expect(screen.queryByTestId("bottom-line")).toBeNull());
    await waitFor(() => expect(d.saved.settings["agentcode.web.keys.enabled"]).toBe("off"));
  });
});

const evil = "https://xn--pple-43d.example/login";

function linkDesktop() {
  const d = desktop();
  d.host.on("open_link", (a) =>
    a.confirmed === true
      ? { kind: "opened", url: evil }
      : { kind: "confirm", url: evil, host: "xn--pple-43d.example", reasons: ["text_differs"] },
  );
  return d;
}

const confirmedOpens = (d: ReturnType<typeof desktop>) =>
  d.host.callsOf("open_link").filter((a) => a.confirmed === true);

describe("the link dialog under the Vim keys", () => {
  it("no key opens the address before the wait is over; then hint mode can", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const d = linkDesktop();
    const { booted } = await boot("#/settings/desktop", d);
    await screen.findByRole("checkbox");
    await ready();
    type("jj");
    const before = active();
    act(() => booted.context.links.open({ url: evil, text: "the docs" }));
    const dialog = await screen.findByRole("dialog");
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    const open = within(dialog).getByRole("button", { name: "Open" });
    expect(active()).toBe(cancel);
    // Every key a hurried person might press: nothing reaches Open.
    type("jkGg");
    press("d", { ctrlKey: true });
    press("u", { ctrlKey: true });
    type("f");
    expect(hintedElements(booted)).toEqual([cancel]);
    press("Escape");
    expect(screen.getByRole("dialog")).toBe(dialog);
    type("i");
    expect(confirmedOpens(d)).toHaveLength(0);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(ARM_DELAY_MS + 10);
    });
    expect((open as HTMLButtonElement).disabled).toBe(false);
    act(() => cancel.focus());
    type("f");
    expect(hintedElements(booted)).toEqual([cancel, open]);
    type(hintLabelOf(booted, open));
    await waitFor(() => expect(confirmedOpens(d)).toHaveLength(1));
    expect(confirmedOpens(d)[0]?.url).toBe(evil);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(active()).toBe(before);
    vi.useRealTimers();
  });

  it("q closes it, opens nothing, and the cursor is back on its row", async () => {
    const d = linkDesktop();
    const { booted } = await boot("#/settings/desktop", d);
    await screen.findByRole("checkbox");
    await ready();
    type("jjj");
    expect(activeRow()).toBe("notifications");
    act(() => booted.context.links.open({ url: evil, text: "the docs" }));
    await screen.findByRole("dialog");
    type("q");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(activeRow()).toBe("notifications");
    expect(confirmedOpens(d)).toHaveLength(0);
  });

  it("j and k scroll an address too long for the window", async () => {
    vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.hasAttribute("data-desktop-link-dialog") ? 900 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.hasAttribute("data-desktop-link-dialog") ? 200 : 0;
    });
    const d = linkDesktop();
    const { booted } = await boot("#/settings/desktop", d);
    await screen.findByRole("checkbox");
    await ready();
    act(() => booted.context.links.open({ url: evil, text: "the docs" }));
    const dialog = await screen.findByRole("dialog");
    type("jj");
    expect(dialog.scrollTop).toBeGreaterThan(0);
    const down = dialog.scrollTop;
    type("k");
    expect(dialog.scrollTop).toBeLessThan(down);
    expect(confirmedOpens(d)).toHaveLength(0);
  });
});

describe("the telemetry question under the Vim keys", () => {
  it("No has the focus, hint mode covers its buttons, q answers No", async () => {
    const d = desktop(INFO, { telemetry: { detail: { prompted: false, forced_off: false } } });
    const { booted } = await boot("#/settings/desktop", d);
    const dialog = await screen.findByRole("dialog", { name: "Send anonymous usage counts?" });
    const no = within(dialog).getByRole("button", { name: "No" });
    await waitFor(() => expect(active()).toBe(no));
    type("f");
    const hinted = hintedElements(booted);
    expect(hinted).toContain(no);
    expect(hinted).toContain(within(dialog).getByRole("button", { name: "Yes, send them" }));
    expect(hinted.every((el) => dialog.contains(el))).toBe(true);
    press("Escape");
    expect(screen.getByRole("dialog")).toBe(dialog);
    type("q");
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("no"));
    expect(d.received.find((r) => r.method === "telemetry/set")?.params.enabled).toBe(false);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

describe("the older server and :restart", () => {
  it("hint mode reaches the notice's buttons", async () => {
    const { booted } = await boot("#/settings/desktop", desktop(INFO, { outdated: { busy: 1 } }));
    const notice = await screen.findByRole("region", { name: "Server from an older version" });
    await ready();
    type("f");
    const hinted = hintedElements(booted);
    expect(hinted).toContain(within(notice).getByRole("button", { name: "Restart server" }));
    expect(hinted).toContain(within(notice).getByRole("button", { name: "Later" }));
    press("Escape");
  });

  it("asks first while sessions are at work, Cancel focused; q cancels", async () => {
    const d = desktop(INFO, { outdated: { busy: 2 } });
    await boot("#/settings/desktop", d);
    const notice = await screen.findByRole("region", { name: "Server from an older version" });
    await ready();
    // After Later the command is still the way to it.
    fireEvent.click(within(notice).getByRole("button", { name: "Later" }));
    act(() => screen.getByRole("main").focus());
    type("j");
    expect(activeRow()).toBe("socket");
    await command("restart");
    const dialog = await screen.findByRole("dialog", {
      name: "Restart the server on this computer?",
    });
    expect(dialog.textContent).toContain("interrupts 2 sessions at work");
    await waitFor(() =>
      expect(active()).toBe(within(dialog).getByRole("button", { name: "Cancel" })),
    );
    type("q");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(d.host.callsOf("local_server_restart")).toHaveLength(0);
    expect(activeRow()).toBe("socket");

    await command("restart");
    const again = await screen.findByRole("dialog", {
      name: "Restart the server on this computer?",
    });
    fireEvent.click(within(again).getByRole("button", { name: "Restart server" }));
    await waitFor(() => expect(d.host.callsOf("local_server_restart")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole("region", { name: /older version/ })).toBeNull());
  });

  it("says so when there is no older server", async () => {
    const d = desktop();
    await boot("#/settings/desktop", d);
    await screen.findByRole("checkbox");
    await ready();
    // Connected to this computer's server first.
    await waitFor(() => expect(d.host.callsOf("local_server_outdated").length).toBeGreaterThan(0));
    await command("restart");
    await waitFor(() => expect(message()).toBe("No older server is running on this computer"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(d.host.callsOf("local_server_restart")).toHaveLength(0);
  });

  it("shows why a restart failed", async () => {
    const d = desktop(INFO, { outdated: { busy: 0 }, restartFails: "permission denied" });
    await boot("#/settings/desktop", d);
    await screen.findByRole("region", { name: "Server from an older version" });
    await ready();
    await command("restart");
    await waitFor(() => expect(message()).toBe("The server was not restarted: permission denied"));
    expect(screen.getByRole("alert").textContent).toContain("permission denied");
  });
});
