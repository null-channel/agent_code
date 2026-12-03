// Themes follow the system by default; a manual choice overrides it and is remembered.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { FakeServer } from "../test/fake-server";
import { renderApp } from "../test/render";
import { ThemeStore } from "./theme";

/** A controllable `matchMedia` for `(prefers-color-scheme: dark)`. */
function fakeMedia(dark: boolean) {
  const listeners = new Set<() => void>();
  const media = {
    matches: dark,
    media: "(prefers-color-scheme: dark)",
    addEventListener: (_: string, l: () => void) => listeners.add(l),
    removeEventListener: (_: string, l: () => void) => listeners.delete(l),
  };
  return {
    matchMedia: () => media as unknown as MediaQueryList,
    set(value: boolean) {
      media.matches = value;
      for (const l of listeners) l();
    },
  };
}

describe("ThemeStore", () => {
  it("follows the system until a choice is made", () => {
    const media = fakeMedia(true);
    const root = document.documentElement;
    const theme = new ThemeStore(window.localStorage, root, media.matchMedia);
    expect(theme.getSnapshot()).toEqual({ preference: "system", resolved: "dark" });
    expect(root.classList.contains("dark")).toBe(true);
    expect(root.dataset.theme).toBe("dark");

    media.set(false);
    expect(theme.getSnapshot().resolved).toBe("light");
    expect(root.classList.contains("dark")).toBe(false);

    theme.set("dark");
    media.set(false);
    expect(theme.getSnapshot()).toEqual({ preference: "dark", resolved: "dark" });
    expect(root.classList.contains("dark")).toBe(true);
    theme.dispose();

    // The choice is remembered.
    const again = new ThemeStore(window.localStorage, root, fakeMedia(false).matchMedia);
    expect(again.getSnapshot()).toEqual({ preference: "dark", resolved: "dark" });
    again.set("system");
    expect(again.getSnapshot()).toEqual({ preference: "system", resolved: "light" });
    expect(window.localStorage.getItem("agentcode.web.theme")).toBeNull();
    again.dispose();
  });

  it("works without matchMedia or storage", () => {
    const theme = new ThemeStore(null, null, null);
    expect(theme.getSnapshot().resolved).toBe("light");
    theme.set("dark");
    expect(theme.getSnapshot().resolved).toBe("dark");
  });
});

describe("theme controls", () => {
  it("switches from the sidebar menu and the appearance settings", async () => {
    const user = userEvent.setup();
    renderApp({ connectorFor: new FakeServer().connectorFor });
    const root = document.documentElement;
    expect(root.classList.contains("dark")).toBe(false);

    const sidebar = within(screen.getByTestId("sidebar"));
    await user.click(sidebar.getByRole("button", { name: "Theme: system" }));
    await user.click(sidebar.getByRole("menuitemradio", { name: "Dark" }));
    expect(root.classList.contains("dark")).toBe(true);

    window.location.hash = "#/settings/appearance";
    const radio = await screen.findByRole("radio", { name: "Light" });
    await user.click(radio);
    await waitFor(() => expect(root.classList.contains("dark")).toBe(false));
    expect(window.localStorage.getItem("agentcode.web.theme")).toBe("light");
  });
});
