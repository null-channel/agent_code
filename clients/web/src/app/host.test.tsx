// What an embedding application takes over through `openLink` and `wording`: links from
// untrusted text go to the host and the page opens nothing; the host's sentences replace the
// browser's where those would be wrong. Without either, the browser's behaviour stays.

import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_WORDING, type ExternalLink, HostContext } from "../common/host";
import { Markdown } from "../common/markdown/Markdown";
import { FakeServer } from "../test/fake-server";
import { renderApp } from "../test/render";

async function links(text: string, openLink?: (link: ExternalLink) => void) {
  const view = render(
    openLink === undefined ? (
      <Markdown text={text} />
    ) : (
      <HostContext.Provider value={{ openLink }}>
        <Markdown text={text} />
      </HostContext.Provider>
    ),
  );
  await waitFor(() => expect(view.container.querySelector("a")).not.toBeNull());
  return Array.from(view.container.querySelectorAll("a"));
}

describe("links in untrusted text", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("go to the host's openLink with their address and visible text, and nothing else", async () => {
    const opened: ExternalLink[] = [];
    const [docs, auto, mail] = await links(
      "[the docs](https://example.com/docs) <https://example.com/auto> [mail me](mailto:a@b.c)",
      (l) => opened.push(l),
    );
    for (const a of [docs, auto, mail]) {
      const click = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
      a?.dispatchEvent(click);
      // The page itself neither navigates nor opens a tab.
      expect(click.defaultPrevented).toBe(true);
    }
    expect(opened).toEqual([
      { url: "https://example.com/docs", text: "the docs" },
      { url: "https://example.com/auto", text: "https://example.com/auto" },
      { url: "mailto:a@b.c", text: "mail me" },
    ]);
  });

  it("go to the host on a middle click too, and keep the right button's menu", async () => {
    const opened: ExternalLink[] = [];
    const [a] = await links("[x](https://example.com/x)", (l) => opened.push(l));
    fireEvent(a as Element, new MouseEvent("auxclick", { bubbles: true, button: 1 }));
    fireEvent(a as Element, new MouseEvent("auxclick", { bubbles: true, button: 2 }));
    expect(opened).toEqual([{ url: "https://example.com/x", text: "x" }]);
  });

  it("send the address safeUrl kept, never the text's own", async () => {
    const opened: ExternalLink[] = [];
    const [a] = await links("[https://good.example](https://EVIL.example/a?b=1)", (l) =>
      opened.push(l),
    );
    a?.click();
    expect(opened[0]?.url).toBe("https://evil.example/a?b=1");
    expect(opened[0]?.text).toBe("https://good.example");
  });

  it("an image's link goes to the host as a link, still never loaded", async () => {
    const opened: ExternalLink[] = [];
    const [a] = await links("![pixel](https://evil.example/p.png)", (l) => opened.push(l));
    a?.click();
    expect(opened).toEqual([{ url: "https://evil.example/p.png", text: "[Image: pixel]" }]);
    expect(document.querySelector("img")).toBeNull();
  });

  it("unsafe addresses are not links, with or without a host", async () => {
    const opened: ExternalLink[] = [];
    const view = render(
      <HostContext.Provider value={{ openLink: (l) => opened.push(l) }}>
        <Markdown text="[a](javascript:alert(1)) [b](file:///etc/passwd) [ok](https://x.example)" />
      </HostContext.Provider>,
    );
    await waitFor(() => expect(view.container.querySelectorAll("a")).toHaveLength(1));
    expect(view.container.textContent).toContain("a");
    expect(opened).toEqual([]);
  });

  it("without a host, open in a new tab as before, with no click handler of their own", async () => {
    const [a] = await links("[x](https://example.com/x)");
    expect(a?.getAttribute("target")).toBe("_blank");
    expect(a?.hasAttribute("data-host-link")).toBe(false);
    const click = new MouseEvent("click", { bubbles: true, cancelable: true });
    a?.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(false);
  });
});

describe("wording", () => {
  it("is the browser's by default", async () => {
    const server = new FakeServer();
    window.location.hash = "#/settings/servers";
    renderApp({ connectorFor: server.connectorFor, saved: [] });
    const note = await screen.findByTestId("server-storage");
    expect(note.textContent).toContain(DEFAULT_WORDING.serverStorage);
  });

  it("is the host's where it gives one: the Servers page and the server dialog", async () => {
    const server = new FakeServer();
    window.location.hash = "#/settings/servers";
    renderApp({
      connectorFor: server.connectorFor,
      saved: [],
      wording: {
        serverStorage: "Servers are kept in the app's data directory.",
        tokenStorage: "Tokens are kept in your system's credential store.",
      },
    });
    const note = await screen.findByTestId("server-storage");
    expect(note.textContent).toContain("Servers are kept in the app's data directory.");
    expect(document.body.textContent).not.toContain("local storage");
    const user = userEvent.setup();
    await user.click(screen.getAllByRole("button", { name: "Add server" })[0] as HTMLElement);
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByText("Tokens are kept in your system's credential store."),
    ).toBeTruthy();
    expect(dialog.textContent).not.toContain("local storage");
  });
});
