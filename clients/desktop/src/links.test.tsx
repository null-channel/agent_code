// Links in agent output: the web app hands a click to the desktop's opener, which asks the
// shell's `open_link`; an address the shell says to show first is shown exactly as the shell
// gave it, and only that address goes back, confirmed. The page itself opens nothing. The
// web app's wording about where tokens are is the desktop's. Booted on a fake shell.

import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { DesktopInfo } from "./context";
import { ARM_DELAY_MS, LinkConfirm, LinkOpener, type LinkOutcome } from "./links";
import { desktop, INFO, start, stop } from "./test/desktop";
import { FakeHost } from "./test/fake-host";
import { desktopWording, tokenPlace } from "./wording";

afterEach(stop);

function shell(answer: (args: Record<string, unknown>) => LinkOutcome | Promise<never>) {
  const host = new FakeHost();
  host.on("open_link", answer);
  const opener = new LinkOpener(host);
  render(<LinkConfirm opener={opener} />);
  return { host, opener };
}

const evil = "https://xn--pple-43d.example/login";

/** The dialog's Open button, once it may be pressed. */
async function armedOpen(dialog: HTMLElement): Promise<HTMLButtonElement> {
  const open = within(dialog).getByRole("button", { name: "Open" }) as HTMLButtonElement;
  await waitFor(() => expect(open.disabled).toBe(false), { timeout: ARM_DELAY_MS * 4 });
  return open;
}

describe("opening a link", () => {
  it("opens an address whose text is itself at once, with no dialog", async () => {
    const { host, opener } = shell((a) => ({ kind: "opened", url: a.url as string }));
    opener.open({ url: "https://example.com/docs", text: "https://example.com/docs" });
    await waitFor(() => expect(host.callsOf("open_link")).toHaveLength(1));
    expect(host.callsOf("open_link")[0]).toEqual({
      url: "https://example.com/docs",
      text: "https://example.com/docs",
      confirmed: false,
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows the address the shell gave, and opens exactly that one when asked", async () => {
    const { host, opener } = shell((a) =>
      a.confirmed === true
        ? { kind: "opened", url: a.url as string }
        : {
            kind: "confirm",
            url: evil,
            host: "xn--pple-43d.example",
            reasons: ["text_differs", "non_ascii_host"],
          },
    );
    opener.open({ url: "https://аpple.example/login", text: "https://apple.example" });
    const dialog = await screen.findByRole("dialog");
    expect(dialog.querySelector("[data-link-address]")?.textContent).toBe(evil);
    expect(dialog.textContent).toContain("xn--pple-43d.example");
    expect(dialog.textContent).toContain("The link's text is not this address.");
    expect(dialog.textContent).toContain("outside plain ASCII");
    // Cancel has the focus: Enter does not open it.
    expect(document.activeElement?.textContent).toBe("Cancel");
    fireEvent.click(await armedOpen(dialog));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(host.callsOf("open_link")[1]).toEqual({ url: evil, text: "", confirmed: true });
  });

  it("ignores a click on Open that comes with the dialog (a double click on the link)", async () => {
    const { host, opener } = shell((a) =>
      a.confirmed === true
        ? { kind: "opened", url: a.url as string }
        : { kind: "confirm", url: evil, host: "xn--pple-43d.example", reasons: ["text_differs"] },
    );
    opener.open({ url: evil, text: "the docs" });
    const dialog = await screen.findByRole("dialog");
    const open = within(dialog).getByRole("button", { name: "Open" }) as HTMLButtonElement;
    expect(open.disabled).toBe(true);
    fireEvent.click(open);
    expect(host.callsOf("open_link").filter((a) => a.confirmed === true)).toHaveLength(0);
    // A moment later it is the person's choice.
    fireEvent.click(await armedOpen(dialog));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(host.callsOf("open_link").filter((a) => a.confirmed === true)).toHaveLength(1);
  });

  it("opens nothing when the person cancels or presses Escape", async () => {
    const { host, opener } = shell(() => ({
      kind: "confirm",
      url: "https://evil.example/",
      host: "evil.example",
      reasons: ["text_differs"],
    }));
    opener.open({ url: "https://evil.example/", text: "the docs" });
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    opener.open({ url: "https://evil.example/", text: "the docs" });
    fireEvent.keyDown(await screen.findByRole("dialog"), { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(host.callsOf("open_link").every((a) => a.confirmed === false)).toBe(true);
  });

  it("says why the shell refused a link", async () => {
    const { opener } = shell(
      () => Promise.reject("the address carries a user name or password") as Promise<never>,
    );
    opener.open({ url: "https://user:pw@example.com/", text: "x" });
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain("This link was not opened");
    expect(within(dialog).getByRole("alert").textContent).toBe(
      "the address carries a user name or password",
    );
  });

  it("keeps the dialog with the reason when the confirmed open fails", async () => {
    const { opener } = shell((a) =>
      a.confirmed === true
        ? (Promise.reject(
            "could not start the program that opens links: xdg-open",
          ) as Promise<never>)
        : { kind: "confirm", url: "mailto:a@b.example", host: null, reasons: ["text_differs"] },
    );
    opener.open({ url: "mailto:a@b.example", text: "write to us" });
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain("mail program");
    fireEvent.click(await armedOpen(dialog));
    await waitFor(() =>
      expect(within(dialog).getByRole("alert").textContent).toContain("xdg-open"),
    );
  });
});

describe("the booted page", () => {
  it("hands links to the shell and says where tokens really are", async () => {
    const d = desktop();
    d.host.on("open_link", (a) => ({ kind: "opened", url: a.url }));
    const b = await start(d);
    b.services.host?.openLink?.({ url: "https://example.com/", text: "https://example.com/" });
    await waitFor(() => expect(d.host.callsOf("open_link")).toHaveLength(1));
    window.location.hash = "#/settings/servers";
    const note = await screen.findByTestId("server-storage");
    expect(note.textContent).toContain("system's credential store");
    expect(note.textContent).toContain(`${INFO.dataDir}/servers.json`);
    expect(document.body.textContent).not.toContain("local storage");
    window.location.hash = "";
  });
});

describe("the wording", () => {
  const info = (secretStore: DesktopInfo["secretStore"]): DesktopInfo => ({ ...INFO, secretStore });

  it("names the credential store, the private file, or both, as the shell found them", () => {
    expect(tokenPlace(info("keychain"))).toMatch(
      /^your system's credential store \(or, if it fails/,
    );
    expect(tokenPlace(info("file"))).toMatch(
      /^a private file only you can read \(.*tokens\.json\)/,
    );
    expect(tokenPlace(info("checking"))).toContain("or where none answers");
    const w = desktopWording(info("file"));
    expect(w.tokenStorage).toContain(`${INFO.dataDir}/tokens.json`);
    expect(w.thisClient).toBe("this app");
    for (const text of [w.serverStorage, w.tokenStorage]) {
      expect(text).not.toMatch(/browser|local storage/);
    }
  });
});
