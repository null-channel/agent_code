// A project's trust around the app: revoking from the project page and from Settings, the
// agents of the new-session dialog as the project sees them, the two refusals the server
// gives an untrusted project, and a project that stops being trusted while the page is open.

import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { rpcError } from "../../test/fake-server";
import {
  agent,
  PROJECT_ID,
  project,
  SESSION_ID,
  session,
  startTrustApp,
  tick,
} from "./test-server";

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

const NOT_TRUSTED =
  "agent `reviewer` is defined by project `webapp`'s own configuration (.agentcode/), which is not loaded because the project is not trusted";

describe("a trusted project", () => {
  it("shows what is loaded on its page and revokes trust after asking", async () => {
    const user = userEvent.setup();
    const server = startTrustApp(
      {
        project: project({ trusted: true }),
        projectAgents: [
          agent("helper", "Helper", { origin: "built_in" }),
          agent("reviewer", "Reviewer", { origin: "project" }),
        ],
      },
      `#/p/${PROJECT_ID}/settings`,
    );
    const trust = await screen.findByTestId("project-trust");
    expect(trust.textContent).toContain("Trusted");
    await within(trust).findByTestId("config-preview");
    const agents = within(trust).getByRole("region", { name: "Agents in this project" });
    await within(agents).findByText("Reviewer");
    expect(agents.querySelector('[data-origin="project"]')).toBeTruthy();
    expect(server.calls("agent/list")).toContainEqual({ project_id: PROJECT_ID });
    expect(sidebar().queryByTestId("trust-marker")).toBeNull();

    // Revoking asks first; cancelling changes nothing.
    await user.click(within(trust).getByRole("button", { name: "Revoke trust…" }));
    let dialog = within(await screen.findByRole("dialog", { name: "Revoke trust" }));
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(server.calls("project/trust")).toHaveLength(0);

    await user.click(within(trust).getByRole("button", { name: "Revoke trust…" }));
    dialog = within(await screen.findByRole("dialog", { name: "Revoke trust" }));
    await user.click(dialog.getByRole("button", { name: "Revoke trust" }));
    await waitFor(() => expect(server.calls("project/trust")).toHaveLength(1));
    expect(server.calls("project/trust")[0]).toEqual(
      expect.objectContaining({ project_id: PROJECT_ID, trusted: false }),
    );
    expect(typeof server.calls("project/trust")[0]?.idempotency_key).toBe("string");
    // Said in place, as revoked here, and the marker is back.
    await screen.findByText(/Trust in this project was revoked\./);
    expect(await sidebar().findByTestId("trust-marker")).toBeTruthy();
  });

  it("lists projects with their trust in Settings, through the extension point", async () => {
    const user = userEvent.setup();
    const server = startTrustApp(
      {
        project: project({ trusted: true }),
        projectAgents: [agent("reviewer", "Reviewer", { origin: "project" })],
      },
      "#/settings/projects",
    );
    const page = await screen.findByRole("region", { name: "Projects" });
    const row = await within(page).findByText("webapp");
    const item = row.closest("li") as HTMLElement;
    expect(within(item).getByTestId("project-trust-status").textContent).toBe("Trusted");
    await within(item).findByText("Reviewer");
    await user.click(within(item).getByRole("button", { name: "Revoke trust…" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Revoke trust" }));
    await user.click(dialog.getByRole("button", { name: "Revoke trust" }));
    await waitFor(() =>
      expect(within(item).getByTestId("project-trust-status").textContent).toBe("Not trusted"),
    );
    expect(server.calls("project/trust")).toHaveLength(1);
  });

  it("without the admin scope, revoking explains the command line instead", async () => {
    const user = userEvent.setup();
    startTrustApp(
      { project: project({ trusted: true }), scopes: ["read", "operate"] },
      `#/p/${PROJECT_ID}/settings`,
    );
    const trust = await screen.findByTestId("project-trust");
    await user.click(within(trust).getByRole("button", { name: "Revoke trust…" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Revoke trust" }));
    expect(dialog.getByTestId("trust-no-admin").textContent).toContain(
      "agentcode projects untrust /home/me/webapp",
    );
    expect(dialog.queryByRole("button", { name: "Revoke trust" })).toBeNull();
  });
});

describe("new-session dialog", () => {
  it("lists agents as the project sees them, each with where it comes from", async () => {
    const user = userEvent.setup();
    const server = startTrustApp({
      project: project({ trusted: true }),
      agents: [agent("helper", "Helper", { origin: "built_in" })],
      projectAgents: [
        agent("helper", "Helper", { origin: "built_in" }),
        agent("mine", "Mine", { origin: "user" }),
        agent("reviewer", "Re‮viewer", { origin: "project" }),
        agent("old", "Old"),
      ],
    });
    await sidebar().findByRole("region", { name: "webapp" });
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    const reviewer = await dialog.findByRole("radio", { name: /This project/ });
    expect(server.calls("agent/list")).toContainEqual({ project_id: PROJECT_ID });
    const label = reviewer.closest("label") as HTMLElement;
    expect(label.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    const badges = (id: string) =>
      (
        dialog
          .getByRole("group", { name: "Agent" })
          .querySelector(`[data-agent-id="${id}"] [data-origin]`) as HTMLElement
      ).textContent;
    expect(badges("helper")).toBe("Built in");
    expect(badges("mine")).toBe("Your configuration");
    expect(badges("reviewer")).toBe("This project");
    expect(badges("old")).toBe("Origin unknown");
    expect(dialog.queryByTestId("trust-banner")).toBeNull();
  });

  it("turns a refusal for an untrusted project into an offer to review it", async () => {
    const user = userEvent.setup();
    const server = startTrustApp({
      // The list was read while the project was trusted; it is not any more.
      agents: [agent("reviewer", "Reviewer", { origin: "project" })],
      handler: (req) => {
        if (req.method === "session/create") throw rpcError(ERROR_CODES.invalid_state, NOT_TRUSTED);
        return undefined;
      },
    });
    await sidebar().findByTestId("trust-marker");
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    await dialog.findByRole("radio", { name: /Reviewer/ });
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    const refusal = await dialog.findByTestId("trust-refusal");
    expect(refusal.textContent).toContain("The session was not started");
    expect(refusal.textContent).toContain("the project is not trusted");
    await user.click(within(refusal).getByRole("button", { name: "Review and trust…" }));
    expect(await screen.findByRole("dialog", { name: "Trust this project" })).toBeTruthy();
    expect(server.calls("session/create")).toHaveLength(1);
  });

  it("shows any other refusal as it is", async () => {
    const user = userEvent.setup();
    startTrustApp({
      project: project({ trusted: true }),
      handler: (req) => {
        if (req.method === "session/create") throw rpcError(ERROR_CODES.invalid_state, "busy");
        return undefined;
      },
    });
    await sidebar().findByRole("region", { name: "webapp" });
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    await dialog.findByRole("radio", { name: /Helper/ });
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    expect((await dialog.findByRole("alert")).textContent).toBe("busy");
    expect(dialog.queryByTestId("trust-refusal")).toBeNull();
  });
});

describe("refusals that are not about trust", () => {
  it("shows an invalid-state refusal for an agent the project does not define as it is", async () => {
    const user = userEvent.setup();
    const server = startTrustApp({
      // Untrusted, with configuration of its own; `helper` is not one of its agents.
      handler: (req) => {
        if (req.method === "session/create") {
          throw rpcError(ERROR_CODES.invalid_state, "agent `helper` is no longer configured");
        }
        return undefined;
      },
    });
    await sidebar().findByTestId("trust-marker");
    await user.click(sidebar().getByRole("button", { name: "New session" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    await dialog.findByRole("radio", { name: /Helper/ });
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    await waitFor(() =>
      expect(
        dialog
          .getAllByRole("alert")
          .some((a) => a.textContent === "agent `helper` is no longer configured"),
      ).toBe(true),
    );
    expect(dialog.queryByTestId("trust-refusal")).toBeNull();
    expect(server.calls("project/config").length).toBeGreaterThan(0);
  });

  it("shows a refused turn on a built-in agent in an untrusted project as it is", async () => {
    const user = userEvent.setup();
    startTrustApp(
      {
        sessions: [session({ agent_id: "helper" })],
        handler: (req) => {
          if (req.method === "turn/start") {
            throw rpcError(ERROR_CODES.invalid_state, "agent `helper` is no longer configured");
          }
          return undefined;
        },
      },
      `#/s/${SESSION_ID}`,
    );
    await screen.findByRole("heading", { level: 1, name: "Fix the tests" });
    const box = await screen.findByLabelText("Prompt");
    await user.type(box, "go on");
    await user.keyboard("{Enter}");
    await screen.findByText(/Not sent: .*no longer configured/);
    expect(screen.queryByTestId("trust-refusal")).toBeNull();
  });
});

describe("trust lost while the page is open", () => {
  it("refuses a turn after trust was revoked, saying why, and offers the trust dialog", async () => {
    const user = userEvent.setup();
    const server = startTrustApp(
      {
        project: project({ trusted: true }),
        sessions: [session({ agent_id: "reviewer" })],
        handler: (req) => {
          if (req.method === "turn/start") {
            throw rpcError(
              ERROR_CODES.invalid_state,
              "this session runs on agent `reviewer` from project `webapp`'s own configuration (.agentcode/), and the project is no longer trusted, so the session cannot start another turn or reopen",
            );
          }
          return undefined;
        },
      },
      `#/s/${SESSION_ID}`,
    );
    await screen.findByRole("heading", { level: 1, name: "Fix the tests" });
    expect(screen.queryByTestId("trust-banner")).toBeNull();

    // Revoked elsewhere: said in place, and the sidebar marker comes back.
    server.changeProject({ trusted: false });
    const banner = await screen.findByTestId("trust-banner");
    await waitFor(() => expect(banner.dataset.trustLost).toBe("elsewhere"));
    expect(banner.textContent).toContain("stopped being trusted while this page was open");
    expect((await sidebar().findByTestId("trust-marker")).textContent).toContain(
      "No longer trusted",
    );

    const box = await screen.findByLabelText("Prompt");
    await user.type(box, "go on");
    await user.keyboard("{Enter}");
    const refusal = await screen.findByTestId("trust-refusal");
    expect(refusal.textContent).toContain("Not sent");
    expect(refusal.textContent).toContain("no longer trusted");
    await user.click(within(refusal).getByRole("button", { name: "Review and trust…" }));
    expect(await screen.findByRole("dialog", { name: "Trust this project" })).toBeTruthy();
  });

  it("clears the notice when the project is trusted again", async () => {
    const server = startTrustApp({ project: project({ trusted: true }) }, `#/s/${SESSION_ID}`);
    await screen.findByRole("heading", { level: 1, name: "Fix the tests" });
    server.changeProject({ trusted: false });
    await screen.findByTestId("trust-banner");
    server.changeProject({ trusted: true });
    await waitFor(() => expect(screen.queryByTestId("trust-banner")).toBeNull());
    await tick();
    expect(sidebar().queryByTestId("trust-marker")).toBeNull();
  });
});
