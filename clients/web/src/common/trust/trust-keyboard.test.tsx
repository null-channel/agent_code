// The trust dialog opened over the new-session dialog, from the keyboard: once the project
// is trusted the banner's button that opened it is gone, and closing the trust dialog must
// leave the focus in the new-session dialog still open under it, not on the page behind.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { startTrustApp } from "./test-server";

describe("the trust dialog over the new-session dialog", () => {
  it("gives the focus back to the new-session dialog when its opener has gone", async () => {
    const user = userEvent.setup();
    startTrustApp();
    const sidebar = within(screen.getByTestId("sidebar"));
    await sidebar.findByTestId("trust-marker");
    await user.click(sidebar.getByRole("button", { name: "New session" }));
    const outer = await screen.findByRole("dialog", { name: "New session" });
    const banner = await within(outer).findByTestId("trust-banner");
    within(banner).getByRole("button", { name: "Review and trust…" }).focus();
    await user.keyboard("{Enter}");
    const trust = within(await screen.findByRole("dialog", { name: "Trust this project" }));
    await trust.findByTestId("config-preview");
    trust.getByTestId("trust-confirm").focus();
    await user.keyboard("{Enter}");
    await trust.findByText(/Trusted\. Its configuration is loaded/);
    // The banner and its button went with the trust.
    await waitFor(() => expect(within(outer).queryByTestId("trust-banner")).toBeNull());
    // The footer's Close (the title bar has one too).
    trust.getAllByRole("button", { name: "Close" }).at(-1)?.focus();
    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Trust this project" })).toBeNull(),
    );
    expect(screen.getByRole("dialog", { name: "New session" })).toBe(outer);
    expect(outer.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).not.toBe(outer);
  });
});
