// Items by kind, made by hand: unknown kinds stay neutral, hostile Markdown stays inert,
// shortened content is marked, request records say what was asked and chosen, and turn
// headers say how the turn went.

import type { AnyItem, Request } from "@agentcode/protocol";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { formatCost, formatDuration } from "../../common";
import { agentText, item, permissionRequest, toolCall, turn, turnView } from "./test-builders";
import { fakeLayout, makeView, mount, recordedSession, viewStore } from "./test-helpers";

function show(items: (t: ReturnType<typeof turn>) => AnyItem[], requests: Request[] = []) {
  const session = recordedSession();
  const t = turn(session.id, 0);
  const list = items(t);
  const store = viewStore(makeView(session, { turns: [turnView(t, list)], requests }));
  const rendered = mount(store);
  return { session, t, list, store, ...rendered };
}

function row(id: string): HTMLElement {
  const el = document.querySelector(`[data-item-id="${id}"]`);
  if (!(el instanceof HTMLElement)) throw new Error(`no row for ${id}`);
  return el;
}

function open(el: HTMLElement) {
  fireEvent.click(within(el).getAllByRole("button")[0] as HTMLElement);
}

describe("unknown things render as something neutral", () => {
  it("an unknown item kind is one line that names it", () => {
    const errors = vi.spyOn(console, "error");
    const { list } = show((t) => [
      item(t, { kind: "hologram", payload: { anything: [1, 2, 3] } }),
      agentText(t, "still here"),
    ]);
    const el = row(list[0]?.id ?? "");
    expect(el.textContent).toBe("Unsupported item: hologram");
    expect(el.getAttribute("data-item-kind")).toBe("hologram");
    expect(screen.getByText("still here")).toBeTruthy();
    expect(errors).not.toHaveBeenCalled();
  });

  it("unknown tool kinds, content types, attachments and statuses", () => {
    const { list } = show((t) => [
      item(t, {
        kind: "user_message",
        content: [
          { type: "text", text: "look" },
          { type: "video", url: "https://example.com/v" },
        ],
      }),
      toolCall(t, "teleport", [{ type: "sculpture", data: 1 }], { status: "pondering" }),
    ]);
    expect(row(list[0]?.id ?? "").textContent).toContain("Unsupported attachment: video");
    const tool = row(list[1]?.id ?? "");
    expect(tool.textContent).toContain("teleport");
    expect(tool.textContent).toContain("pondering");
    expect(tool.querySelector('[data-tool-kind="teleport"]')).not.toBeNull();
    open(tool);
    expect(tool.textContent).toContain("Unsupported content: sculpture");
  });

  it("an unknown request kind and an unknown resolution", () => {
    const session = recordedSession();
    const t = turn(session.id, 0);
    const odd = {
      ...permissionRequest(session.id, t, { id: "req_0002" }),
      kind: "telepathy",
      status: "resolved",
      resolution: { type: "nod" },
    } as unknown as Request;
    show(() => [], [odd]);
    const rec = document.querySelector('[data-request-record="req_0002"]');
    expect(rec?.textContent).toContain("Request (telepathy)");
    expect(rec?.textContent).toContain("Answered (nod)");
  });
});

describe("agent output is untrusted", () => {
  it("hostile Markdown in an agent message stays inert", async () => {
    const pwned = vi.fn();
    Object.assign(window, { pwned });
    const hostile = [
      "# Title",
      '<script>window.pwned("script")</script>',
      '<img src="x" onerror="window.pwned(\'img\')">',
      "<a href=\"javascript:window.pwned('a')\">html link</a>",
      "[md link](javascript:window.pwned('md'))",
      "![picture](https://tracker.example/pixel.png)",
      '<div style="position:fixed;inset:0">overlay</div>',
      '<iframe src="https://example.com"></iframe>',
      "[fine](https://example.com/docs)",
    ].join("\n\n");
    const { list } = show((t) => [agentText(t, hostile)]);
    const el = row(list[0]?.id ?? "");
    // Wait for the Markdown renderer to load and render the heading.
    await waitFor(() => expect(el.querySelector("h1")).not.toBeNull());
    expect(el.querySelector("script, img, iframe, object, embed, style")).toBeNull();
    for (const node of el.querySelectorAll("*")) {
      for (const attr of node.getAttributeNames()) {
        expect(attr.startsWith("on"), `${node.tagName} ${attr}`).toBe(false);
      }
      if (node.closest("[data-agent-message]") !== null && node.tagName !== "BUTTON") {
        expect(node.getAttribute("style")).toBeNull();
      }
    }
    for (const a of el.querySelectorAll("a")) {
      const href = a.getAttribute("href") ?? "";
      expect(href === "" || /^(https?:|mailto:)/.test(href), href).toBe(true);
    }
    const fine = within(el).getByRole("link", { name: "fine" });
    expect(fine.getAttribute("href")).toBe("https://example.com/docs");
    expect(fine.getAttribute("rel")).toContain("noopener");
    expect(pwned).not.toHaveBeenCalled();
  });

  it("tool output and reasoning are text, not HTML", () => {
    const { list } = show((t) => [
      toolCall(t, "execute", [
        {
          type: "terminal",
          command: "<b>rm</b>",
          output: "<img src=x onerror=alert(1)>",
          truncated: false,
        },
      ]),
    ]);
    const tool = row(list[0]?.id ?? "");
    open(tool);
    expect(tool.querySelector("img, b")).toBeNull();
    expect(tool.querySelector("[data-terminal-output]")?.textContent).toBe(
      "<img src=x onerror=alert(1)>",
    );
  });
});

describe("tool calls", () => {
  it("previews the first command and opens to the whole list with one shared result", () => {
    const commands = [
      "git status --short",
      "cat /work/docs/build-plan.md",
      "rg -n -i 'session|archive' docs/architecture.md | head -65",
      "rg -n 'archive|session_list' clients crates/ac-server | head -180",
    ];
    const command = `/usr/bin/zsh -lc "${commands.join("; ")}"`;
    const cwd = "/work/agentcode";
    const { list } = show((t) => [
      toolCall(
        t,
        "execute",
        [{ type: "terminal", command, cwd, output: "combined", exit_code: 0, truncated: false }],
        {
          tool: { kind: "execute", name: "shell", title: `Run \`${command}\`` },
          input: { command, cwd },
        },
      ),
    ]);
    const tool = row(list[0]?.id ?? "");
    const header = within(tool).getByRole("button");
    expect(header.textContent).toContain("git status --short");
    expect(header.textContent).toContain("+3 more");
    expect(header.textContent).not.toContain("zsh");
    open(tool);
    const lines = within(tool).getByRole("list", { name: "Commands" });
    expect(Array.from(lines.querySelectorAll("code"), (el) => el.textContent)).toEqual(commands);
    expect(tool.querySelector("[data-tool-input]")).toBeNull();
    expect(within(tool).getByText(cwd)).toBeTruthy();
    expect(within(tool).getByText("combined")).toBeTruthy();
    expect(within(tool).getByText("Exit code 0")).toBeTruthy();
    fireEvent.click(within(tool).getByText("Original command"));
    expect(within(tool).getByText(command)).toBeTruthy();
  });

  it("keeps descriptive titles and input fields beyond the command", () => {
    const command = "ls && pwd";
    const { list } = show((t) => [
      toolCall(t, "execute", [{ type: "terminal", command, output: "", truncated: false }], {
        input: { command, timeout: 10 },
      }),
    ]);
    const tool = row(list[0]?.id ?? "");
    expect(within(tool).getByRole("button").textContent).toContain("A execute call");
    open(tool);
    expect(tool.querySelector("[data-tool-input]")?.textContent).toContain('"timeout": 10');
    expect(within(tool).getByText("&&")).toBeTruthy();
  });

  it("are a compact line that opens to input, output, diff and nested items", () => {
    const { list } = show((t) => {
      const call = toolCall(
        t,
        "edit",
        [
          {
            type: "diff",
            path: "src/a.rs",
            added: 3,
            removed: 1,
            unified: "@@\n-a\n+b",
            truncated: true,
          },
          { type: "text", text: "done", truncated: true },
          { type: "terminal", command: "cargo fmt", output: "ok", exit_code: 2, truncated: true },
        ],
        { input: { path: "src/a.rs" } } as never,
      );
      return [call, agentText(t, "inside", { parent_id: call.id } as never)];
    });
    const tool = row(list[0]?.id ?? "");
    const line = within(tool).getAllByRole("button")[0] as HTMLElement;
    expect(line.getAttribute("aria-expanded")).toBe("false");
    expect(line.textContent).toContain("A edit call");
    expect(tool.querySelector("[data-diff-summary]")?.textContent).toBe("+3 -1");
    expect(line.textContent).toContain("exit 2");
    expect(line.textContent).toContain("1 step");
    // Collapsed: no output, no nested items.
    expect(tool.querySelector("[data-terminal]")).toBeNull();
    open(tool);
    expect(line.getAttribute("aria-expanded")).toBe("true");
    expect(tool.querySelectorAll("[data-shortened]")).toHaveLength(3);
    expect(tool.querySelector("[data-tool-input]")?.textContent).toContain('"path": "src/a.rs"');
    expect(tool.querySelector('[data-exit-code="2"]')).not.toBeNull();
    expect(within(tool).getByRole("list", { name: "Steps inside" }).textContent).toContain(
      "inside",
    );
  });

  it("stays open when scrolled away and back (the state lives above the rows)", async () => {
    const restore = fakeLayout(400, 40);
    try {
      const { list } = show((t) => [
        toolCall(t, "read", [{ type: "text", text: "x", truncated: false }]),
        ...Array.from({ length: 60 }, (_, i) => agentText(t, `filler ${i}`)),
      ]);
      const id = list[0]?.id ?? "";
      const scroller = screen.getByRole("region", { name: "Conversation" });
      const scrollTo = async (top: number) =>
        act(async () => {
          scroller.scrollTop = top;
          fireEvent.scroll(scroller);
        });
      await scrollTo(0);
      await waitFor(() => expect(document.querySelector(`[data-item-id="${id}"]`)).not.toBeNull());
      await act(async () => open(row(id)));
      expect(row(id).querySelector("[data-tool-text]")).not.toBeNull();
      // Away: the row unmounts.
      await scrollTo(scroller.scrollHeight);
      await waitFor(() => expect(document.querySelector(`[data-item-id="${id}"]`)).toBeNull());
      // Back: it mounts again, still open.
      await scrollTo(0);
      await waitFor(() => expect(document.querySelector(`[data-item-id="${id}"]`)).not.toBeNull());
      expect(row(id).querySelector("[data-tool-text]")).not.toBeNull();
    } finally {
      restore();
    }
  });

  it.each(["ls -la", "/bin/sh -c 'ls -la && pwd'"])(
    "copies the original command %s and messages",
    async (command) => {
      const writeText = vi.fn(() => Promise.resolve());
      Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
      try {
        const { list } = show((t) => [
          toolCall(t, "execute", [{ type: "terminal", command, output: "", truncated: false }]),
          agentText(t, "copy me"),
        ]);
        const tool = row(list[0]?.id ?? "");
        open(tool);
        await act(async () =>
          fireEvent.click(within(tool).getByRole("button", { name: "Copy command" })),
        );
        expect(writeText).toHaveBeenCalledWith(command);
        const msg = row(list[1]?.id ?? "");
        await act(async () =>
          fireEvent.click(within(msg).getByRole("button", { name: "Copy message" })),
        );
        expect(writeText).toHaveBeenCalledWith("copy me");
      } finally {
        Reflect.deleteProperty(navigator, "clipboard");
      }
    },
  );

  it("a copy that cannot happen says so instead of failing silently", async () => {
    const writeText = vi.fn(() => Promise.reject(new Error("denied")));
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    try {
      const { list } = show((t) => [agentText(t, "copy me")]);
      const msg = row(list[0]?.id ?? "");
      await act(async () =>
        fireEvent.click(within(msg).getByRole("button", { name: "Copy message" })),
      );
      expect(within(msg).getByRole("button", { name: "Could not copy" })).toBeTruthy();
    } finally {
      Reflect.deleteProperty(navigator, "clipboard");
    }
    // No clipboard at all (a page served over plain HTTP from another host).
    const { list } = show((t) => [agentText(t, "no clipboard")]);
    const msg = row(list[0]?.id ?? "");
    await act(async () =>
      fireEvent.click(within(msg).getByRole("button", { name: "Copy message" })),
    );
    expect(within(msg).getByRole("button", { name: "Could not copy" })).toBeTruthy();
  });
});

describe("user messages", () => {
  it("show file references, selections, diagnostics and image placeholders", () => {
    const { list } = show((t) => [
      item(t, {
        kind: "user_message",
        content: [
          { type: "text", text: "fix this" },
          { type: "file", path: "src/lib.rs", range: { start_line: 3, end_line: 9 } },
          {
            type: "selection",
            path: "src/main.rs",
            range: { start_line: 1, end_line: 1 },
            text: "fn main() {}",
          },
          {
            type: "diagnostics",
            path: "src/lib.rs",
            entries: [{ line: 4, severity: "error", message: "mismatched types" }],
          },
          { type: "image", media_type: "image/svg+xml", data: "PHN2Zz4=", size: 2048 },
        ],
      }),
    ]);
    const el = row(list[0]?.id ?? "");
    expect(el.querySelector('[data-attachment="file"]')?.textContent).toBe("src/lib.rs:3-9");
    expect(el.querySelector('[data-attachment="selection"]')?.textContent).toContain(
      "fn main() {}",
    );
    expect(el.querySelector('[data-attachment="diagnostics"]')?.textContent).toContain(
      "4: error: mismatched types",
    );
    // SVG is never drawn from bytes; it stays a labelled placeholder.
    expect(el.querySelector("img")).toBeNull();
    expect(el.querySelector('[data-attachment="image"]')?.textContent).toContain(
      "Image (image/svg+xml, 2.0 kB)",
    );
  });
});

describe("request records", () => {
  it("say what was asked, what was chosen and by whom; an open one leaves a slot", () => {
    const session = recordedSession();
    const t = turn(session.id, 0);
    const call = toolCall(t, "execute", []);
    const answered = permissionRequest(session.id, t, {
      id: "req_0001",
      item_id: call.id,
      status: "resolved",
      resolution: { type: "option", option_id: "deny", note: "not now" },
      resolved_by: { client: "agentcode.nvim", kind: "editor" },
    });
    const expired = permissionRequest(session.id, t, { id: "req_0002", status: "expired" });
    const declined = {
      ...permissionRequest(session.id, t, { id: "req_0003", status: "resolved" }),
      kind: "question",
      question: {
        questions: [
          { id: "pw", text: "Password?", allow_other: true, multi: false, secret: true },
          {
            id: "br",
            header: "Branch",
            text: "Which branch?",
            allow_other: false,
            multi: false,
            secret: false,
            options: [{ id: "dev", label: "dev" }],
          },
        ],
      },
      resolution: {
        type: "answers",
        answers: { pw: { option_ids: [], text: "hunter2" }, br: { option_ids: ["dev"] } },
      },
    } as unknown as Request;
    const pending = permissionRequest(session.id, t, { id: "req_0004" });
    const store = viewStore(
      makeView(session, {
        turns: [turnView(t, [call])],
        requests: [answered, expired, declined, pending],
      }),
    );
    mount(store);
    const a = document.querySelector('[data-request-record="req_0001"]') as HTMLElement;
    expect(a.textContent).toContain("Permission: Run `rm -rf build`");
    expect(a.querySelector("[data-request-answer]")?.textContent).toBe("Deny (not now)");
    expect(a.textContent).toContain("by agentcode.nvim (editor)");
    expect(row(call.id).contains(a)).toBe(true);
    expect(document.querySelector('[data-request-record="req_0002"]')?.textContent).toContain(
      "Not answered (expired)",
    );
    const q = document.querySelector('[data-request-record="req_0003"]') as HTMLElement;
    expect(q.textContent).toContain("Branch: dev");
    expect(q.textContent).toContain("(hidden)");
    expect(q.textContent).not.toContain("hunter2");
    const slot = document.querySelector('[data-request-slot="req_0004"]') as HTMLElement;
    expect(slot.textContent).toContain("Waiting for an answer");
  });
});

describe("turn headers", () => {
  it("show number, status, duration and cost; failures say so with their error", () => {
    const session = recordedSession();
    const done = turn(session.id, 0, {
      usage: {
        duration_ms: { total: 65_000, working: 60_000, waiting: 5_000 },
        cost: { amount: 0.0421, currency: "USD", source: "reported" },
      },
    });
    const failed = turn(session.id, 1, { status: "failed", error: "the agent process exited" });
    const running = turn(session.id, 2, { status: "running" });
    mount(
      viewStore(
        makeView(session, {
          turns: [
            turnView(done, [agentText(done, "a")]),
            turnView(failed, []),
            turnView(running, []),
          ],
        }),
      ),
    );
    const h0 = document.querySelector(`[data-turn="${done.id}"]`) as HTMLElement;
    expect(h0.textContent).toContain("Turn 1");
    expect(h0.textContent).toContain("Done");
    expect(h0.querySelector("[data-turn-duration]")?.textContent).toBe(formatDuration(65_000));
    expect(h0.querySelector("[data-turn-cost]")?.textContent).toBe(
      formatCost({ amount: 0.0421, currency: "USD", source: "reported" }, undefined).text,
    );
    const h1 = document.querySelector(`[data-turn="${failed.id}"]`) as HTMLElement;
    expect(h1.textContent).toContain("Failed");
    expect(document.querySelector(`[data-turn-end="failed"]`)?.textContent).toContain(
      "the agent process exited",
    );
    const h2 = document.querySelector(`[data-turn="${running.id}"]`) as HTMLElement;
    expect(h2.textContent).toContain("Running");
    expect(h2.querySelector("[data-turn-duration]")).toBeNull();
  });
});
