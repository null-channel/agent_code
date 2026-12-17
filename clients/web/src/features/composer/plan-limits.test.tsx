import type { RateLimitInfo } from "@agentcode/protocol";
import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { CAPS, openSession, resetComposerState, runningTurn, SESSION_ID } from "./test-session";

beforeEach(resetComposerState);

const usage = { billing: "subscription" } as const;
const weekly: RateLimitInfo = { limit: "1w", status: "allowed", used_fraction: 0.32 };
const planButton = () => screen.queryByRole("button", { name: /^Plan ·/ });
const limits = () => screen.getByRole("region", { name: "Subscription limits" });

describe("subscription limits", () => {
  it("shows the tightest window, updates in place and opens the same limits in Usage", async () => {
    const user = userEvent.setup();
    const { server } = await openSession({ usage, rateLimit: weekly });
    const update = (info: RateLimitInfo) =>
      server.event({
        scope: "session",
        session_id: SESSION_ID,
        ts: new Date().toISOString(),
        type: "rate_limit.updated",
        data: { info },
      });
    const button = await screen.findByRole("button", { name: /Plan · Weekly 68% left/ });
    await user.click(button);
    expect(within(limits()).getByText("68% left")).toBeTruthy();
    const reset = new Date(Date.now() + 90 * 60_000).toISOString();
    update({ limit: "five_hour", used_fraction: 0.84, status: "warning", resets_at: reset });
    expect(await screen.findByText("Near limit · 16% left")).toBeTruthy();
    expect(within(limits()).getByText(/Resets in 1h/)).toBeTruthy();
    expect(within(limits()).getByText("Updated just now")).toBeTruthy();
    expect(planButton()?.textContent).toContain("16% left");
    update({ ...weekly, used_fraction: 0.47 });
    expect(await screen.findByText("53% left")).toBeTruthy();
    expect(within(limits()).queryByText("68% left")).toBeNull();
    await user.keyboard("{Escape}");
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
    await user.click(button);
    await user.click(document.body);
    expect(button.getAttribute("aria-expanded")).toBe("false");
    await user.click(button);
    await user.click(screen.getByRole("link", { name: "View session usage" }));
    await screen.findByRole("heading", { name: "This session" });
    expect(within(limits()).getByText("53% left")).toBeTruthy();
    expect(within(limits()).getByText("Near limit · 16% left")).toBeTruthy();
    expect(
      within(limits())
        .getByText(/Resets in 1h.* · /)
        .getAttribute("datetime"),
    ).toBe(reset);
    update({ limit: "five_hour", status: "rejected", message: "Try again later" });
    expect(await screen.findByText("Try again later")).toBeTruthy();
    expect(within(limits()).getByText("Limit reached")).toBeTruthy();
    expect(within(limits()).queryByText(/16% left/)).toBeNull();
  });

  it("uses live billing for a mixed session and warns even without a provider warning", async () => {
    const user = userEvent.setup();
    await openSession({
      usage: { billing: "mixed" },
      turns: [{ ...runningTurn(), usage }],
      rateLimit: { ...weekly, used_fraction: 0.999 },
    });
    await user.click(await screen.findByRole("button", { name: /Weekly <1% left/ }));
    expect(within(limits()).getByText("Near limit · <1% left")).toBeTruthy();
  });

  it.each([
    { billing: "metered", rate_limits: true },
    { billing: "unknown", rate_limits: true },
    { billing: "subscription", rate_limits: false },
  ])(
    "hides plan data with $billing billing and rate_limits=$rate_limits",
    async ({ billing, rate_limits }) => {
      const user = userEvent.setup();
      await openSession({ usage: { billing }, caps: { ...CAPS, rate_limits }, rateLimit: weekly });
      expect(planButton()).toBeNull();
      await user.click(screen.getByRole("tab", { name: "Usage" }));
      await screen.findByRole("heading", { name: "This session" });
      expect(screen.queryByText("Subscription limits")).toBeNull();
    },
  );

  it("waits for a fresh report after a reset", async () => {
    const user = userEvent.setup();
    await openSession({ usage, rateLimit: { ...weekly, resets_at: "2020-01-01T00:00:00Z" } });
    expect(planButton()).toBeNull();
    await user.click(screen.getByRole("tab", { name: "Usage" }));
    expect(await screen.findByText(/Waiting for the agent to report/)).toBeTruthy();
    expect(within(limits()).queryByText(/% left/)).toBeNull();
  });
});
