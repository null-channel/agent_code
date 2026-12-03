// The first-launch telemetry question: asked once, No by default, the report shown on
// request, any answer recorded here and applied on the server, and not asked when the app or
// the server has it recorded as asked.

import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { askState, TELEMETRY_ASKED_KEY } from "./telemetry";
import { desktop, INFO, start, stop } from "./test/desktop";

afterEach(stop);

const NOT_ASKED = { detail: { prompted: false, forced_off: false } };

describe("the first-launch telemetry question", () => {
  it("reads the server's status", () => {
    const status = { enabled: false, reason: "" };
    expect(askState({ ...status, detail: { prompted: false } })).toBe("ask");
    expect(askState({ ...status, detail: { prompted: true } })).toBe("asked");
    expect(askState({ ...status, detail: { prompted: false, forced_off: true } })).toBe("skip");
    expect(askState(status)).toBe("ask");
  });

  it("asks once, with No focused, shows the report on request, and records No", async () => {
    const d = desktop(INFO, { telemetry: NOT_ASKED });
    await start(d);
    const dialog = await screen.findByRole("dialog", { name: "Send anonymous usage counts?" });
    expect(dialog.textContent).toContain("never prompts, code, paths, names");
    await waitFor(() => expect(document.activeElement?.textContent).toBe("No"));
    fireEvent.click(screen.getByRole("button", { name: /Show exactly what a report/ }));
    const report = await screen.findByLabelText("The next report");
    expect(report.textContent).toContain('"install_id": "8c1f"');
    fireEvent.click(screen.getByRole("button", { name: "No" }));
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("no"));
    const set = d.received.filter((r) => r.method === "telemetry/set");
    expect(set.map((r) => r.params.enabled)).toEqual([false]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Escape is No", async () => {
    const d = desktop(INFO, { telemetry: NOT_ASKED });
    await start(d);
    const dialog = await screen.findByRole("dialog", { name: "Send anonymous usage counts?" });
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("no"));
    expect(d.received.find((r) => r.method === "telemetry/set")?.params.enabled).toBe(false);
  });

  it("applies a Yes through the server's telemetry method", async () => {
    const d = desktop(INFO, { telemetry: NOT_ASKED });
    await start(d);
    fireEvent.click(await screen.findByRole("button", { name: "Yes, send them" }));
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("yes"));
    expect(d.received.find((r) => r.method === "telemetry/set")?.params.enabled).toBe(true);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not ask when the server has it recorded as asked, and remembers that", async () => {
    const d = desktop(INFO, { telemetry: { detail: { prompted: true } } });
    await start(d);
    await waitFor(() => expect(d.saved.settings[TELEMETRY_ASKED_KEY]).toBe("server"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(d.received.some((r) => r.method === "telemetry/set")).toBe(false);
  });

  it("does not ask when it is forced off on the server", async () => {
    const d = desktop(INFO, { telemetry: { detail: { prompted: false, forced_off: true } } });
    await start(d);
    await waitFor(() => expect(d.received.some((r) => r.method === "telemetry/status")).toBe(true));
    await new Promise((r) => setTimeout(r, 30));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("never asks again once asked, whatever the answer", async () => {
    const d = desktop(INFO, { telemetry: NOT_ASKED, settings: { [TELEMETRY_ASKED_KEY]: "no" } });
    await start(d);
    await waitFor(() => expect(d.received.some((r) => r.method === "session/list")).toBe(true));
    await new Promise((r) => setTimeout(r, 30));
    expect(d.received.some((r) => r.method === "telemetry/status")).toBe(false);
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
