// Scrolling the conversation and what is in it from the keyboard alone (docs/keyboard.md,
// round 0): the conversation is a Tab stop, and tool text, terminal output, code blocks and
// Markdown tables become Tab stops (named, so the arrow keys scroll them) only while their
// content does not fit.

import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CodeBlock } from "../../common/code/CodeBlock";
import { VirtualList } from "../../common/components/VirtualList";
import MarkdownImpl from "../../common/markdown/MarkdownImpl";
import { ToolBlock } from "./ToolCall";

afterEach(() => {
  vi.restoreAllMocks();
});

/** Makes every element matching `match` report content larger than itself. */
function overflowing(match: (el: HTMLElement) => boolean) {
  const size = (big: number) =>
    function (this: HTMLElement) {
      return match(this) ? big : 0;
    };
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(size(800));
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(size(200));
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(size(800));
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(size(200));
}

describe("scrolling from the keyboard", () => {
  it("makes the conversation a Tab stop", async () => {
    const user = userEvent.setup();
    render(
      <VirtualList
        items={["a", "b"]}
        getKey={(r) => r}
        renderItem={(r) => <p>{r}</p>}
        estimateSize={20}
        label="Conversation"
      />,
    );
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Conversation" }));
  });

  it("reaches tool text and terminal output that overflow, by name", async () => {
    overflowing((el) => el.tagName === "PRE");
    const user = userEvent.setup();
    render(
      <>
        <ToolBlock block={{ type: "text", text: "many lines", truncated: false }} />
        <ToolBlock
          block={{
            type: "terminal",
            command: "ls",
            output: "many files",
            truncated: false,
          }}
        />
      </>,
    );
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Tool text" }));
    await user.tab(); // the terminal's copy button
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Terminal output" }));
  });

  it("adds no Tab stop for a short code block, and one for a wide code block", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<CodeBlock code="x = 1" language="python" noCopy />);
    await user.tab();
    expect(document.activeElement).toBe(document.body);
    unmount();
    overflowing((el) => el.tagName === "PRE");
    render(<CodeBlock code="a very long line" language="python" noCopy />);
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Code (python)" }));
  });

  it("puts a wide Markdown table in a box the keyboard can scroll", async () => {
    overflowing((el) => el.classList.contains("ac-table-scroll"));
    const user = userEvent.setup();
    render(<MarkdownImpl text={"| a | b |\n|---|---|\n| 1 | 2 |\n"} />);
    await user.tab();
    const box = screen.getByRole("region", { name: "Table" });
    expect(document.activeElement).toBe(box);
    expect(box.querySelector("table")).not.toBeNull();
  });
});
