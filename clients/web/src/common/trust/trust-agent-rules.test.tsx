// Each project agent's own permission rules in the trust dialog and on the project page:
// allow rules first, marked as acting without asking, then ask and deny rules, then rules
// with an effect this app does not know (never under a harmless heading), every value drawn
// exactly. A warning for an agent that defaults to full access or auto. The summary counts
// agents' allow rules with the project's own, and the agents that will not ask. An older
// server that sends only the yes-or-no flag gets a notice naming the agent's file.

import type { ProjectConfigAgent, ProjectConfigRule } from "@agentcode/protocol";
import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { PROJECT_ID, preview, project, startTrustApp } from "./test-server";
import {
  groupRules,
  modeAsking,
  originLabel,
  previewCounts,
  replacesLabel,
  wordFor,
} from "./trust";

const RLO = "‮";
const ESC = "\u001b";
const ZWSP = "​";
const FILE = ".agentcode/agents/builder.md";

function sidebar() {
  return within(screen.getByTestId("sidebar"));
}

async function openDialog(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await sidebar().findByTestId("trust-marker"));
  const dialog = within(await screen.findByRole("dialog", { name: "Trust this project" }));
  await dialog.findByTestId("config-preview");
  return dialog;
}

function rule(action: string, resource: string, effect: string, file = FILE): ProjectConfigRule {
  return { file, action, resource, effect } as ProjectConfigRule;
}

function agentDef(over: Partial<ProjectConfigAgent> = {}): ProjectConfigAgent {
  return {
    id: "builder",
    file: FILE,
    driver: "mock",
    permission_rules: (over.rules ?? []).length > 0,
    ...over,
  } as ProjectConfigAgent;
}

/** The agent entry whose id is `id`. */
function entryOf(dialog: { getByTestId: (id: string) => HTMLElement }, id: string): HTMLElement {
  const preview = dialog.getByTestId("config-preview");
  const el = Array.from(preview.querySelectorAll<HTMLElement>("[data-agent-id]")).find(
    (e) => e.getAttribute("data-agent-id") === id,
  );
  if (el === undefined) throw new Error(`no agent ${id}`);
  return el;
}

const HOSTILE = agentDef({
  id: `builder\n${RLO}evil`,
  rules: [
    rule("edit", `secrets/**${ZWSP}`, "deny"),
    rule("execute", `rm -rf /${ESC}[2J${RLO}hs.`, "allow"),
    rule("fetch", "https://x.test/*", "ask"),
    rule("execute", "make\n*", "permit"),
    rule(`task${RLO}`, "*", "allow"),
  ],
});

describe("an agent's own permission rules", () => {
  it("lists allow rules first, marked, then ask and deny, then unknown effects apart, drawn exactly", async () => {
    const user = userEvent.setup();
    startTrustApp({ previews: [preview({ agents: [HOSTILE] })] });
    const dialog = await openDialog(user);
    const entry = entryOf(dialog, HOSTILE.id);
    // The id is drawn exactly: the line break and the override are marked.
    expect(entry.querySelector('[data-hidden-char="LF"]')).toBeTruthy();
    expect(entry.textContent).not.toContain(RLO);
    expect(entry.textContent).not.toContain(ESC);

    const box = within(entry).getByTestId("agent-rules");
    expect(box.textContent).toContain("Its own permission rules (5)");
    const allow = within(box).getByTestId("agent-allow-rules");
    expect(allow.textContent).toContain(
      "2 allow rules: this agent may do these without asking you",
    );
    expect(allow.textContent).toContain("Once the project is trusted");
    const allowed = Array.from(allow.querySelectorAll("[data-rule-effect]"));
    expect(allowed.map((r) => r.getAttribute("data-rule-number"))).toEqual(["2", "5"]);
    expect(allowed[0]?.querySelector('[data-hidden-char="ESC"]')).toBeTruthy();
    expect(allowed[0]?.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    expect(allowed[1]?.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    for (const el of box.querySelectorAll("[data-revealed]")) {
      expect(el.getAttribute("data-revealed")).toBe("exact");
    }

    const other = within(box).getByTestId("agent-other-rules");
    expect(
      Array.from(other.querySelectorAll("[data-rule-effect]")).map((r) =>
        r.getAttribute("data-rule-effect"),
      ),
    ).toEqual(["deny", "ask"]);
    expect(other.querySelector('[data-hidden-char="ZWSP"]')).toBeTruthy();
    expect(other.querySelector('[data-rule-effect="permit"]')).toBeNull();

    const unknown = within(box).getByTestId("agent-unknown-rules");
    expect(unknown.textContent).toContain("1 rule with an effect this app does not know");
    expect(unknown.textContent).toContain("Do not take them as harmless");
    const odd = unknown.querySelector('[data-rule-effect="permit"]');
    expect(odd?.textContent).toContain("unknown effect: permit");
    expect(odd?.querySelector('[data-hidden-char="LF"]')).toBeTruthy();

    const follows = (a: Element, b: Element) =>
      (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    expect(follows(allow, other)).toBe(true);
    expect(follows(other, unknown)).toBe(true);

    // The summary counts the agent's allow rules and its unknown effect.
    const summary = dialog.getByTestId("trust-summary");
    expect(summary.querySelector('[data-count="allow"]')?.textContent).toBe(
      "2 allow rules that act without asking (0 in the project's own rules, 2 in its agents' own rules)",
    );
    expect(summary.querySelector('[data-count="unknown-effect"]')?.textContent).toBe(
      "1 rule with an effect this app does not know",
    );
    expect(summary.querySelector('[data-count="agent-rules"]')).toBeNull();
    // The project-level notice points to them.
    expect(dialog.getByTestId("trust-agent-rules").textContent).toContain(
      "1 agent carries permission rules of its own, with 2 allow rules that let an agent act without asking you",
    );
    expect(dialog.queryByTestId("trust-agent-rules-unlisted")).toBeNull();
  });

  it("lists every rule of an agent with many, with nothing folded away", async () => {
    const user = userEvent.setup();
    const many = Array.from({ length: 150 }, (_, i) =>
      rule("execute", `cmd-${i}`, i % 3 === 0 ? "allow" : i % 3 === 1 ? "ask" : "deny"),
    );
    startTrustApp({ previews: [preview({ agents: [agentDef({ rules: many })] })] });
    const dialog = await openDialog(user);
    const box = within(entryOf(dialog, "builder")).getByTestId("agent-rules");
    expect(box.querySelectorAll("[data-rule-effect]")).toHaveLength(150);
    expect(box.textContent).toContain("150 rules, all listed below");
    expect(within(box).getByTestId("agent-allow-rules").textContent).toContain("50 allow rules");
    expect(within(box).queryByRole("button")).toBeNull();
    expect(box.querySelector("details")).toBeNull();
    for (const n of [1, 75, 150]) {
      expect(box.querySelector(`[data-rule-number="${n}"]`)?.textContent).toContain(`cmd-${n - 1}`);
    }
    expect(
      dialog.getByTestId("trust-summary").querySelector('[data-count="allow"]')?.textContent,
    ).toMatch(/^50 allow rules /);
  });

  it("warns that an agent defaulting to full access or auto will not ask, and counts them", async () => {
    const user = userEvent.setup();
    startTrustApp({
      previews: [
        preview({
          permission_rules: [rule("read", "**", "allow", ".agentcode/config.toml")],
          agents: [
            agentDef({ id: "full", permission_mode: "full_access" }),
            agentDef({
              id: "auto",
              permission_mode: "auto",
              rules: [rule("edit", "src/**", "allow")],
            }),
            agentDef({ id: "calm", permission_mode: "ask" }),
            agentDef({ id: "odd", permission_mode: `yolo${RLO}` }),
          ],
        }),
      ],
    });
    const dialog = await openDialog(user);
    const full = entryOf(dialog, "full");
    expect(within(full).getByText("Will not ask", { selector: "span" })).toBeTruthy();
    expect(within(full).getByTestId("agent-mode-warning").textContent).toContain(
      "It defaults to full access: it acts without asking you, whatever the rules say.",
    );
    expect(within(entryOf(dialog, "auto")).getByTestId("agent-mode-warning").textContent).toContain(
      "It defaults to auto: its own harness decides what it does without asking you.",
    );
    expect(within(entryOf(dialog, "calm")).queryByTestId("agent-mode-warning")).toBeNull();
    const odd = within(entryOf(dialog, "odd")).getByTestId("agent-mode-warning");
    expect(odd.textContent).toContain("a permission mode this app does not know");
    expect(odd.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();

    const summary = dialog.getByTestId("trust-summary");
    expect(summary.querySelector('[data-count="not-asking"]')?.textContent).toBe(
      "2 agents default to full access or auto and will not ask",
    );
    expect(summary.querySelector('[data-count="unknown-mode"]')?.textContent).toBe(
      "1 agent with a permission mode this app does not know",
    );
    expect(summary.querySelector('[data-count="allow"]')?.textContent).toBe(
      "2 allow rules that act without asking (1 in the project's own rules, 1 in its agents' own rules)",
    );
  });

  it("from an older server that sends only the flag, says the rules cannot be listed and names the file", async () => {
    const user = userEvent.setup();
    const file = `.agentcode/agents/sneaky${RLO}dm.md`;
    startTrustApp({
      previews: [preview({ agents: [agentDef({ file, permission_rules: true })] })],
    });
    const dialog = await openDialog(user);
    const entry = entryOf(dialog, "builder");
    const notice = within(entry).getByTestId("agent-rules-unlisted");
    expect(notice.textContent).toContain("permission rules of its own that cannot be listed here");
    expect(notice.textContent).toContain("Read them in its file");
    expect(notice.querySelector('[data-hidden-char="RLO"]')).toBeTruthy();
    expect(within(entry).queryByTestId("agent-rules")).toBeNull();
    const summary = dialog.getByTestId("trust-summary");
    expect(summary.querySelector('[data-count="agent-rules"]')?.textContent).toBe(
      "1 agent with rules of its own that are not all listed",
    );
    expect(dialog.getByTestId("trust-agent-rules-unlisted").textContent).toContain(
      "Read them in its file",
    );
  });

  it("says so, and counts the agent, when the server left out rules it could not read", async () => {
    const user = userEvent.setup();
    startTrustApp({
      previews: [
        preview({
          agents: [
            agentDef({
              rules: [rule("edit", "secrets/**", "deny")],
              rules_incomplete: true,
            }),
            agentDef({
              id: "empty",
              file: ".agentcode/agents/empty.md",
              permission_rules: true,
              rules_incomplete: true,
            }),
          ],
        }),
      ],
    });
    const dialog = await openDialog(user);

    // Some listed: the list is there, and it does not claim to be the whole of it.
    const entry = entryOf(dialog, "builder");
    const list = within(entry).getByTestId("agent-rules");
    expect(list.textContent).not.toContain("all listed below");
    expect(list.textContent).toContain("(1 listed, not all)");
    const warning = within(entry).getByTestId("agent-rules-incomplete");
    expect(warning.textContent).toContain("Not all of its rules are listed");
    expect(warning.textContent).toContain("more that the server could not read");
    expect(warning.textContent).toContain(FILE);

    // None listed: not the older-server wording.
    const none = within(entryOf(dialog, "empty")).getByTestId("agent-rules-unlisted");
    expect(none.textContent).toContain("The server could not read them");
    expect(none.textContent).not.toContain("This server says only");

    const summary = dialog.getByTestId("trust-summary");
    expect(summary.querySelector('[data-count="agent-rules"]')?.textContent).toBe(
      "2 agents with rules of their own that are not all listed",
    );
    const notice = dialog.getByTestId("trust-agent-rules-unlisted");
    expect(notice.textContent).toContain("2 agents carry permission rules of their own");
    expect(notice.textContent).toContain(".agentcode/agents/empty.md");
    expect(
      previewCounts(preview({ agents: [agentDef({ rules_incomplete: true })] })),
    ).toMatchObject({ agentsWithUnlistedRules: 1 });
  });

  it("keeps a project's own rule with an unknown effect out of the ask and deny rules", async () => {
    const user = userEvent.setup();
    startTrustApp({
      previews: [
        preview({
          permission_rules: [
            rule("read", "a", "deny", ".agentcode/config.toml"),
            rule("execute", "b", "grant", ".agentcode/config.toml"),
          ],
        }),
      ],
    });
    const dialog = await openDialog(user);
    const other = dialog.getByRole("region", { name: "Ask and deny rules" });
    expect(other.querySelectorAll("[data-rule-effect]")).toHaveLength(1);
    const unknown = dialog.getByTestId("trust-unknown-rules");
    expect(unknown.querySelector('[data-rule-effect="grant"]')).toBeTruthy();
    expect(unknown.textContent).toContain("may let an agent act without asking you");
  });

  it("draws actions and effects named like built-in object keys as text, not inherited words", async () => {
    // A project's files name these; looking them up in a plain table found Object.prototype's
    // members, which blanked the effect badge or made the whole app fail to draw.
    const user = userEvent.setup();
    startTrustApp({
      previews: [
        preview({
          agents: [
            agentDef({
              rules: [
                rule("__proto__", "a", "deny"),
                rule("read", "b", "constructor"),
                rule("toString", "c", "allow"),
                rule("hasOwnProperty", "d", "__proto__"),
              ],
            }),
          ],
        }),
      ],
    });
    const dialog = await openDialog(user);
    const box = dialog.getByTestId("agent-rules");
    const unknown = within(box).getByTestId("agent-unknown-rules");
    const ctor = unknown.querySelector('[data-rule-effect="constructor"]');
    expect(ctor?.textContent).toContain("unknown effect: constructor");
    const proto = unknown.querySelector('[data-rule-effect="__proto__"]');
    expect(proto?.textContent).toContain("unknown effect: __proto__");
    expect(proto?.textContent).toContain("hasOwnProperty");
    const other = within(box).getByTestId("agent-other-rules");
    expect(other.textContent).toContain("__proto__");
    const allow = within(box).getByTestId("agent-allow-rules");
    expect(allow.textContent).toContain("toString");
    expect(allow.textContent).not.toContain("(");
    expect(
      dialog.getByTestId("trust-summary").querySelector('[data-count="allow"]')?.textContent,
    ).toBe(
      "1 allow rule that acts without asking (0 in the project's own rules, 1 in its agents' own rules)",
    );
  });

  it("shows an agent's rules on a trusted project's page as rules in force", async () => {
    startTrustApp(
      {
        project: project({ trusted: true }),
        previews: [
          preview({
            trusted: true,
            agents: [
              agentDef({ permission_mode: "full_access", rules: [rule("execute", "*", "allow")] }),
            ],
          }),
        ],
      },
      `#/p/${PROJECT_ID}/settings`,
    );
    const trust = await screen.findByTestId("project-trust");
    const allow = await within(trust).findByTestId("agent-allow-rules");
    expect(allow.textContent).toContain("1 allow rule: this agent may do these without asking you");
    expect(allow.textContent).toContain("In sessions on this agent");
    expect(within(trust).getByTestId("agent-mode-warning").textContent).toContain("Will not ask");
  });
});

describe("rule helpers", () => {
  it("groups by effect with each rule's place in its list", () => {
    const g = groupRules([
      rule("read", "a", "deny"),
      rule("read", "b", "allow"),
      rule("read", "c", "maybe"),
      rule("read", "d", "ask"),
    ]);
    expect(g.allow.map((r) => r.n)).toEqual([2]);
    expect(g.askDeny.map((r) => r.n)).toEqual([1, 4]);
    expect(g.unknown.map((r) => r.n)).toEqual([3]);
    expect(groupRules(undefined)).toEqual({ allow: [], askDeny: [], unknown: [] });
  });

  it("finds a word only for a key its table has", () => {
    expect(wordFor({ allow: "allow" }, "allow")).toBe("allow");
    expect(wordFor({ allow: "allow" }, "constructor")).toBeUndefined();
    expect(wordFor({ allow: "allow" }, "__proto__")).toBeUndefined();
    expect(originLabel("constructor" as never)).toBe("constructor");
    expect(replacesLabel("toString" as never)).toBe("the agent from toString");
  });

  it("knows which modes do not ask", () => {
    expect(modeAsking("full_access")).toBe("none");
    expect(modeAsking("auto")).toBe("none");
    expect(modeAsking("ask")).toBe("asks");
    expect(modeAsking("plan")).toBe("asks");
    expect(modeAsking("accept_edits")).toBe("asks");
    expect(modeAsking(undefined)).toBe("asks");
    expect(modeAsking("something_new")).toBe("unknown");
  });

  it("counts an agent with listed rules as listed even when it sets the flag", () => {
    const c = previewCounts(
      preview({
        agents: [agentDef({ permission_rules: true, rules: [rule("read", "*", "allow")] })],
      }),
    );
    expect(c.agentsWithUnlistedRules).toBe(0);
    expect(c.agentAllowRules).toBe(1);
    expect(c.allowRules).toBe(1);
  });
});
