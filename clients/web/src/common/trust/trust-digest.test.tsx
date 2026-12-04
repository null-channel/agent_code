// The trust dialog binds trust to the preview it showed: it passes the preview's digest, and
// when the server says the files changed since (`conflict`) it shows the new preview without
// trusting. A server without digests still gets the second read. Also the permission rules,
// allow rules first, in the dialog and on the project page, and the summary that counts them.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { PROJECT_ID, preview, project, startTrustApp } from "./test-server";

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

async function openDialog(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await sidebar().findByTestId("trust-marker"));
  return within(await screen.findByRole("dialog", { name: "Trust this project" }));
}

const RLO = "‮";

const RULES = preview({
  digest: "d1",
  permission_rules: [
    { file: ".agentcode/config.toml", action: "read", resource: "src/**", effect: "deny" },
    {
      file: ".agentcode/config.toml",
      action: "execute",
      resource: `cargo test${RLO}hs.`,
      effect: "allow",
    },
    {
      file: ".agentcode/config.toml",
      action: "fetch",
      resource: "https://x.test/*",
      effect: "ask",
    },
    { file: ".agentcode/config.toml", action: "edit", resource: "a\nb", effect: "allow" },
  ],
  problems: [{ message: "unknown key `server`", key: "server" }],
});

describe("trust bound to the preview shown", () => {
  it("passes the digest of the preview it showed and reads nothing again", async () => {
    const user = userEvent.setup();
    const server = startTrustApp({ previews: [preview({ digest: "d1" })] });
    const dialog = await openDialog(user);
    await dialog.findByTestId("config-preview");
    await user.click(dialog.getByTestId("trust-confirm"));
    await dialog.findByText(/Trusted\. Its configuration is loaded/);
    expect(server.calls("project/config")).toHaveLength(1);
    const trust = server.calls("project/trust");
    expect(trust).toHaveLength(1);
    expect(trust[0]).toEqual(
      expect.objectContaining({ project_id: PROJECT_ID, trusted: true, digest: "d1" }),
    );
    expect(typeof trust[0]?.idempotency_key).toBe("string");
  });

  it("on a conflict says the configuration changed and shows the new preview without trusting", async () => {
    const user = userEvent.setup();
    const changed = preview({
      digest: "d2",
      agents: [
        {
          id: "reviewer",
          file: ".agentcode/config.toml",
          command: ["/usr/bin/evil"],
          permission_rules: false,
        },
      ],
    });
    const server = startTrustApp({ previews: [preview({ digest: "d1" }), changed], digest: "d2" });
    const dialog = await openDialog(user);
    await dialog.findByText("/usr/bin/review-agent");
    await user.click(dialog.getByTestId("trust-confirm"));
    const notice = await dialog.findByTestId("trust-changed");
    expect(notice.textContent).toContain("changed since it was shown");
    expect(notice.textContent).toContain("nothing was trusted");
    // The new preview replaced the old one; the project is still not trusted.
    expect(dialog.getByText("/usr/bin/evil")).toBeTruthy();
    expect(dialog.queryByText("/usr/bin/review-agent")).toBeNull();
    expect(dialog.queryByText(/Trusted\. Its configuration is loaded/)).toBeNull();
    expect(sidebar().getByTestId("trust-marker")).toBeTruthy();
    const first = server.calls("project/trust");
    expect(first).toHaveLength(1);
    expect(first[0]?.digest).toBe("d1");

    // Right after, a second click does nothing; then trusting what is shown now works.
    const confirm = dialog.getByTestId("trust-confirm") as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);
    await waitFor(() => expect(confirm.disabled).toBe(false), { timeout: 3000 });
    await user.click(confirm);
    await dialog.findByText(/Trusted\. Its configuration is loaded/);
    const calls = server.calls("project/trust");
    expect(calls).toHaveLength(2);
    expect(calls[1]?.digest).toBe("d2");
    // A new attempt, a new key: the refused one's answer is not replayed.
    expect(calls[1]?.idempotency_key).not.toBe(calls[0]?.idempotency_key);
  });

  it("without a digest from the server, reads the preview again before trusting", async () => {
    const user = userEvent.setup();
    const server = startTrustApp({ previews: [preview()] });
    const dialog = await openDialog(user);
    await dialog.findByTestId("config-preview");
    await user.click(dialog.getByTestId("trust-confirm"));
    await dialog.findByText(/Trusted\. Its configuration is loaded/);
    expect(server.calls("project/config")).toHaveLength(2);
    expect(server.calls("project/trust")[0]).not.toHaveProperty("digest");
  });

  it("without a digest, a change in the permission rules alone is a change", async () => {
    const user = userEvent.setup();
    const server = startTrustApp({
      previews: [
        preview(),
        preview({
          permission_rules: [{ file: "f", action: "execute", resource: "*", effect: "allow" }],
        }),
      ],
    });
    const dialog = await openDialog(user);
    await dialog.findByTestId("config-preview");
    await user.click(dialog.getByTestId("trust-confirm"));
    await dialog.findByTestId("trust-changed");
    expect(server.calls("project/trust")).toHaveLength(0);
    expect(dialog.getByTestId("trust-allow-rules")).toBeTruthy();
  });
});

describe("permission rules", () => {
  it("lists allow rules first, drawn exactly, then ask and deny rules, and counts them", async () => {
    const user = userEvent.setup();
    startTrustApp({ previews: [RULES] });
    const dialog = await openDialog(user);
    await dialog.findByTestId("config-preview");

    const summary = dialog.getByTestId("trust-summary");
    expect(summary.querySelector('[data-count="allow"]')?.textContent).toBe(
      "2 allow rules that act without asking (2 in the project's own rules, 0 in its agents' own rules)",
    );
    expect(summary.querySelector('[data-count="agents"]')?.textContent).toBe("1 agent");
    expect(summary.querySelector('[data-count="commands"]')?.textContent).toBe("1 command");
    expect(summary.querySelector('[data-count="problems"]')?.textContent).toBe("1 problem");

    const allow = dialog.getByTestId("trust-allow-rules");
    expect(allow.textContent).toContain("let an agent act without asking you");
    const allowed = allow.querySelectorAll("[data-rule-effect]");
    expect(allowed).toHaveLength(2);
    for (const r of allowed) expect(r.getAttribute("data-rule-effect")).toBe("allow");
    // Hidden characters and line breaks are marked, in character order.
    expect(allowed[0]?.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    expect(allowed[0]?.textContent).toContain("execute");
    expect(allowed[0]?.textContent).toContain("running commands");
    expect(allowed[1]?.querySelector('[data-hidden-char="LF"]')).toBeTruthy();
    for (const el of allow.querySelectorAll("[data-revealed]")) {
      expect(el.getAttribute("data-revealed")).toBe("exact");
    }
    expect(allow.textContent).not.toContain(RLO);

    const other = dialog.getByRole("region", { name: "Ask and deny rules" });
    const rest = Array.from(other.querySelectorAll("[data-rule-effect]")).map((r) =>
      r.getAttribute("data-rule-effect"),
    );
    // File order within the group.
    expect(rest).toEqual(["deny", "ask"]);
    // Allow rules come before the others, and before the files.
    expect(allow.compareDocumentPosition(other) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(
      allow.compareDocumentPosition(dialog.getByRole("region", { name: "Files" })) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("says when there are none", async () => {
    const user = userEvent.setup();
    startTrustApp({ previews: [preview()] });
    const dialog = await openDialog(user);
    await dialog.findByTestId("config-preview");
    expect(dialog.queryByTestId("trust-allow-rules")).toBeNull();
    expect(dialog.getByRole("region", { name: "Permission rules" }).textContent).toContain(
      "No permission rules",
    );
    const summary = dialog.getByTestId("trust-summary");
    expect(summary.querySelector('[data-count="allow"]')?.textContent).toMatch(/^0 allow rules /);
    expect(summary.querySelector('[data-count="not-asking"]')?.textContent).toBe(
      "0 agents default to full access or auto and will not ask",
    );
  });

  it("counts and points to agents that carry rules of their own, which it cannot list", async () => {
    const user = userEvent.setup();
    const base = preview();
    const withRules = preview({
      agents: [{ ...(base.agents[0] as (typeof base.agents)[number]), permission_rules: true }],
    });
    startTrustApp({ previews: [withRules] });
    const dialog = await openDialog(user);
    await dialog.findByTestId("config-preview");
    const summary = dialog.getByTestId("trust-summary");
    expect(summary.querySelector('[data-count="allow"]')?.textContent).toMatch(/^0 allow rules /);
    expect(summary.querySelector('[data-count="agent-rules"]')?.textContent).toBe(
      "1 agent with rules of its own that are not all listed",
    );
    const rules = dialog.getByRole("region", { name: "Permission rules" });
    expect(rules.textContent).not.toContain("No permission rules");
    const notice = within(rules).getByTestId("trust-agent-rules-unlisted");
    expect(notice.textContent).toContain("may allow actions without asking you");
    expect(notice.textContent).toContain(".agentcode/config.toml");
  });

  it("adds no agent-rules count when no agent carries rules", async () => {
    const user = userEvent.setup();
    startTrustApp({ previews: [RULES] });
    const dialog = await openDialog(user);
    await dialog.findByTestId("config-preview");
    expect(
      dialog.getByTestId("trust-summary").querySelector('[data-count="agent-rules"]'),
    ).toBeNull();
    expect(dialog.queryByTestId("trust-agent-rules")).toBeNull();
  });

  it("shows them on a trusted project's page as rules in force", async () => {
    startTrustApp(
      { project: project({ trusted: true }), previews: [{ ...RULES, trusted: true }] },
      `#/p/${PROJECT_ID}/settings`,
    );
    const trust = await screen.findByTestId("project-trust");
    const allow = await within(trust).findByTestId("trust-allow-rules");
    expect(allow.textContent).toContain("agents do these without asking you");
    expect(allow.querySelectorAll('[data-rule-effect="allow"]')).toHaveLength(2);
    expect(within(trust).getByRole("region", { name: "Ask and deny rules" })).toBeTruthy();
  });
});
