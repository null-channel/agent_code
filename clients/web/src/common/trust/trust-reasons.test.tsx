// Why trust changed, from the `project.changed` event's reason, and the leftovers of the last
// review: the dialog says when more is below, the project page reads its files again when the
// project changes, a refused turn is forgotten once the project is trusted again, copying the
// command line copies the real characters, and a project agent's display name is shown.

import { ERROR_CODES } from "@agentcode/protocol";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { rpcError } from "../../test/fake-server";
import {
  agent,
  PROJECT_ID,
  preview,
  project,
  SESSION_ID,
  session,
  startTrustApp,
  tick,
} from "./test-server";

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

const RLO = "‮";

describe("why trust was lost", () => {
  it("says the server withdrew it because a turn changed the configuration, with a way to see it", async () => {
    const user = userEvent.setup();
    const server = startTrustApp({ project: project({ trusted: true }) }, `#/s/${SESSION_ID}`);
    await screen.findByRole("heading", { level: 1, name: "Fix the tests" });
    server.changeProject({ trusted: false }, "suspended");
    const banner = await screen.findByTestId("trust-banner");
    await waitFor(() => expect(banner.dataset.trustLost).toBe("suspended"));
    expect(banner.textContent).toContain("withdrew trust");
    expect(banner.textContent).toContain("a turn changed the project's own configuration");
    await user.click(within(banner).getByRole("button", { name: "See what it contains now…" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Trust this project" }));
    await dialog.findByTestId("config-preview");
  });

  it("says a turn was cut off and could not be checked", async () => {
    const server = startTrustApp(
      { project: project({ trusted: true }) },
      `#/p/${PROJECT_ID}/settings`,
    );
    await screen.findByText(/Trusted: the server loads/);
    server.changeProject({ trusted: false }, "suspended_unchecked");
    const notice = await screen.findByTestId("project-trust-lost");
    await waitFor(() => expect(notice.dataset.trustLost).toBe("suspended_unchecked"));
    expect(notice.textContent).toContain("a turn was cut off");
    expect(notice.textContent).toContain("could check");
  });

  it("says it was revoked, and on the project page offers to see it after a suspension", async () => {
    const user = userEvent.setup();
    const server = startTrustApp(
      { project: project({ trusted: true }) },
      `#/p/${PROJECT_ID}/settings`,
    );
    await screen.findByText(/Trusted: the server loads/);
    server.changeProject({ trusted: false }, "untrusted");
    let notice = await screen.findByTestId("project-trust-lost");
    await waitFor(() => expect(notice.dataset.trustLost).toBe("revoked"));
    expect(notice.textContent).toContain("revoked elsewhere");

    server.changeProject({ trusted: true }, "trusted");
    await screen.findByText(/Trusted: the server loads/);
    server.changeProject({ trusted: false }, "suspended");
    notice = await screen.findByTestId("project-trust-lost");
    await waitFor(() => expect(notice.dataset.trustLost).toBe("suspended"));
    await user.click(screen.getByRole("button", { name: "See what it contains now…" }));
    expect(await screen.findByRole("dialog", { name: "Trust this project" })).toBeTruthy();
  });

  it("treats an unknown or absent reason as an ordinary change", async () => {
    const server = startTrustApp({ project: project({ trusted: true }) }, `#/s/${SESSION_ID}`);
    await screen.findByRole("heading", { level: 1, name: "Fix the tests" });
    server.changeProject({ trusted: false }, "moon_phase");
    const banner = await screen.findByTestId("trust-banner");
    await waitFor(() => expect(banner.dataset.trustLost).toBe("elsewhere"));
    expect(banner.textContent).toContain("stopped being trusted while this page was open");
  });
});

describe("leftovers", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("says when the dialog's body has more below, until it is scrolled to the end", async () => {
    const user = userEvent.setup();
    const proto = HTMLElement.prototype;
    vi.spyOn(proto, "scrollHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.hasAttribute("data-dialog-body") ? 1000 : 0;
    });
    vi.spyOn(proto, "clientHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.hasAttribute("data-dialog-body") ? 300 : 0;
    });
    startTrustApp();
    await user.click(await sidebar().findByTestId("trust-marker"));
    const dialog = await screen.findByRole("dialog", { name: "Trust this project" });
    const more = await within(dialog).findByTestId("dialog-more-below");
    expect(more.textContent).toContain("More below");
    const body = dialog.querySelector("[data-dialog-body]") as HTMLElement;
    body.scrollTop = 700;
    fireEvent.scroll(body);
    await waitFor(() => expect(within(dialog).queryByTestId("dialog-more-below")).toBeNull());
  });

  it("reads the project's files again when the project changes", async () => {
    const server = startTrustApp(
      {
        project: project({ trusted: true }),
        previews: [
          preview({ trusted: true }),
          preview({
            trusted: true,
            agents: [
              {
                id: "reviewer",
                file: ".agentcode/config.toml",
                command: ["/usr/bin/new-agent"],
                permission_rules: false,
              },
            ],
          }),
        ],
      },
      `#/p/${PROJECT_ID}/settings`,
    );
    const loaded = await screen.findByRole("region", { name: "Loaded from this project" });
    await within(loaded).findByText("/usr/bin/review-agent");
    // An event that changes nothing in the project itself still reads the files again.
    server.changeProject({});
    await within(loaded).findByText("/usr/bin/new-agent");
    expect(within(loaded).queryByText("/usr/bin/review-agent")).toBeNull();
    expect(server.calls("project/config").length).toBeGreaterThanOrEqual(2);
  });

  it("forgets a turn refused for lack of trust once the project is trusted again", async () => {
    const user = userEvent.setup();
    const server = startTrustApp(
      {
        project: project({ trusted: true }),
        sessions: [session({ agent_id: "reviewer" })],
        handler: (req) => {
          if (req.method === "turn/start") {
            throw rpcError(ERROR_CODES.invalid_state, "the project is no longer trusted");
          }
          return undefined;
        },
      },
      `#/s/${SESSION_ID}`,
    );
    await screen.findByRole("heading", { level: 1, name: "Fix the tests" });
    server.changeProject({ trusted: false }, "untrusted");
    await screen.findByTestId("trust-banner");
    const box = await screen.findByLabelText("Prompt");
    await user.type(box, "go on");
    await user.keyboard("{Enter}");
    await screen.findByTestId("trust-refusal");

    server.changeProject({ trusted: true }, "trusted");
    await waitFor(() => expect(screen.queryByTestId("trust-refusal")).toBeNull());
    // Lost again later: the old refusal does not come back.
    server.changeProject({ trusted: false }, "untrusted");
    await screen.findByTestId("trust-banner");
    await tick();
    expect(screen.queryByTestId("trust-refusal")).toBeNull();
  });

  it("forgets a refused new session once the project is trusted", async () => {
    const user = userEvent.setup();
    startTrustApp({
      agents: [agent("reviewer", "Reviewer", { origin: "project" })],
      handler: (req) => {
        if (req.method === "session/create") {
          throw rpcError(ERROR_CODES.invalid_state, "the project is not trusted");
        }
        return undefined;
      },
    });
    await sidebar().findByTestId("trust-marker");
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    await dialog.findByRole("radio", { name: /Reviewer/ });
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    const refusal = await dialog.findByTestId("trust-refusal");
    await user.click(within(refusal).getByRole("button", { name: "Review and trust…" }));
    const trust = within(await screen.findByRole("dialog", { name: "Trust this project" }));
    await trust.findByTestId("config-preview");
    await user.click(trust.getByTestId("trust-confirm"));
    await trust.findByText(/Trusted\. Its configuration is loaded/);
    await waitFor(() => expect(dialog.queryByTestId("trust-refusal")).toBeNull());
  });

  it("copies the real characters of the command line, not the markers' labels", async () => {
    const user = userEvent.setup();
    const root = `/home/me/web${RLO}app`;
    startTrustApp({ scopes: ["read", "operate"], project: project({ root }) });
    await user.click(await sidebar().findByTestId("trust-marker"));
    const dialog = within(await screen.findByRole("dialog", { name: "Trust this project" }));
    const note = await dialog.findByTestId("trust-no-admin");
    const expected = `agentcode projects trust '${root}'`;

    // The copy button.
    await user.click(within(note).getByTestId("trust-copy-command"));
    expect(await navigator.clipboard.readText()).toBe(expected);
    expect(within(note).getByText("Copied.")).toBeTruthy();

    // A selection of the command, copied with the keyboard or the menu.
    const code = note.querySelector("code") as HTMLElement;
    expect(code.textContent).toContain("RLO");
    const range = document.createRange();
    range.selectNodeContents(code);
    const selection = window.getSelection() as Selection;
    selection.removeAllRanges();
    selection.addRange(range);
    const setData = vi.fn();
    fireEvent.copy(code, { clipboardData: { setData } });
    expect(setData).toHaveBeenCalledWith("text/plain", expected);
    selection.removeAllRanges();
  });

  it("copies the whole command when the selection starts or ends just outside it", async () => {
    const user = userEvent.setup();
    const root = `/home/me/web${RLO}app 'x`;
    startTrustApp({ scopes: ["read", "operate"], project: project({ root }) });
    await user.click(await sidebar().findByTestId("trust-marker"));
    const dialog = within(await screen.findByRole("dialog", { name: "Trust this project" }));
    const note = await dialog.findByTestId("trust-no-admin");
    const code = note.querySelector("code") as HTMLElement;
    // A click selects all of it: a triple click would stop at the first marker.
    expect(code.className).toContain("select-all");
    // A selection of the whole element, from just before it to just after it, as a browser
    // makes for an element that selects as a whole.
    const parent = code.parentNode as Node;
    const at = Array.from(parent.childNodes).indexOf(code);
    const range = document.createRange();
    range.setStart(parent, at);
    range.setEnd(parent, at + 1);
    const selection = window.getSelection() as Selection;
    selection.removeAllRanges();
    selection.addRange(range);
    const setData = vi.fn();
    fireEvent.copy(code, { clipboardData: { setData } });
    expect(setData).toHaveBeenCalledWith(
      "text/plain",
      `agentcode projects trust '/home/me/web${RLO}app '\\''x'`,
    );

    // A selection that reaches other text is left to the browser.
    range.setStart(note, 0);
    selection.removeAllRanges();
    selection.addRange(range);
    const other = vi.fn();
    fireEvent.copy(code, { clipboardData: { setData: other } });
    expect(other).not.toHaveBeenCalled();
    selection.removeAllRanges();
  });

  it("draws the project's name in the sidebar with hidden characters marked", async () => {
    startTrustApp({ project: project({ name: `odd${RLO}dir 'x` }) });
    const link = await sidebar().findByRole("link", { name: /odd/ });
    expect(link.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    expect(link.querySelector('[data-revealed="exact"]')).toBeTruthy();
    expect(link.textContent).not.toContain(RLO);
  });

  it("shows a project agent's display name in the session header and the sidebar, marked", async () => {
    startTrustApp(
      {
        project: project({ trusted: true }),
        agents: [agent("helper", "Helper", { origin: "built_in" })],
        projectAgents: [
          agent("helper", "Helper", { origin: "built_in" }),
          agent("reviewer", `Project Reviewer${RLO}gpj.exe`, { origin: "project" }),
        ],
        sessions: [session({ agent_id: "reviewer" })],
      },
      `#/s/${SESSION_ID}`,
    );
    await screen.findByRole("heading", { level: 1, name: "Fix the tests" });
    // The name comes from the project's files: hidden characters are marked, never drawn.
    const header = screen.getByTestId("session-agent");
    await waitFor(() => expect(header.textContent).toContain("Project Reviewer"));
    expect(header.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    expect(header.textContent).not.toContain(RLO);
    const link = sidebar()
      .getByRole("navigation", { name: "Projects and sessions" })
      .querySelector(`[data-session-id="${SESSION_ID}"]`) as HTMLElement;
    await waitFor(() => expect(link.textContent).toContain("Project Reviewer"));
    expect(link.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    expect(link.textContent).not.toContain(RLO);
  });
});
