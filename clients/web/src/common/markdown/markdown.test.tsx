// Agent output is untrusted: Markdown rendering drops raw HTML and scripts, keeps only
// http, https and mailto links, opens links in a new tab without the opener, and never
// loads an image.

import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { CodeBlock, HIGHLIGHT_LIMIT } from "../code/CodeBlock";
import { Markdown } from "./Markdown";
import { safeUrl } from "./safe-url";

async function renderMarkdown(text: string): Promise<HTMLElement> {
  const { container } = render(<Markdown text={text} />);
  // Wait for the lazy renderer to replace the plain-text fallback.
  await waitFor(() =>
    expect(container.querySelector(".ac-markdown > p.whitespace-pre-wrap")).toBeNull(),
  );
  return container;
}

describe("safeUrl", () => {
  it.each([
    ["https://example.com/a?b#c", "https://example.com/a?b#c"],
    ["http://example.com", "http://example.com/"],
    ["mailto:me@example.com", "mailto:me@example.com"],
    ["  https://example.com", "https://example.com/"],
  ])("keeps %s", (url, out) => {
    expect(safeUrl(url)).toBe(out);
  });

  it.each([
    "javascript:alert(1)",
    "JaVaScRiPt:alert(1)",
    "\u0001javascript:alert(1)",
    " javascript:alert(1)",
    "java\tscript:alert(1)",
    "data:text/html,<script>alert(1)</script>",
    "vbscript:msgbox",
    "file:///etc/passwd",
    "/relative/path",
    "#anchor",
    "",
    null,
  ])("drops %s", (url) => {
    expect(safeUrl(url)).toBeNull();
  });
});

describe("Markdown", () => {
  it("renders Markdown", async () => {
    const c = await renderMarkdown("# Title\n\nSome **bold** and `code`.\n\n- one\n- two");
    expect(c.querySelector("h1")?.textContent).toBe("Title");
    expect(c.querySelector("strong")?.textContent).toBe("bold");
    expect(c.querySelectorAll("li")).toHaveLength(2);
  });

  it("drops raw HTML, scripts and event handlers", async () => {
    const c = await renderMarkdown(
      [
        "before",
        "",
        "<script>window.__pwned = true</script>",
        "",
        '<img src="x" onerror="window.__pwned = true">',
        "",
        '<a href="javascript:alert(1)">html link</a>',
        "",
        '<iframe src="https://evil.example"></iframe>',
        "",
        'after <b onclick="alert(1)">inline</b>',
      ].join("\n"),
    );
    expect(c.querySelector("script")).toBeNull();
    expect(c.querySelector("iframe")).toBeNull();
    expect(c.querySelector("img")).toBeNull();
    expect(c.querySelector("b")).toBeNull();
    expect(c.querySelector("[onerror], [onclick]")).toBeNull();
    expect(c.innerHTML).not.toContain("javascript:");
    expect(c.textContent).toContain("before");
    expect(c.textContent).toContain("after");
    expect((window as { __pwned?: boolean }).__pwned).toBeUndefined();
  });

  it("keeps safe links, opening them in a new tab without the opener", async () => {
    const c = await renderMarkdown(
      "[docs](https://example.com/docs) and <https://example.com/auto> and [mail](mailto:a@b.c)",
    );
    const links = Array.from(c.querySelectorAll("a"));
    expect(links.map((a) => a.getAttribute("href"))).toEqual([
      "https://example.com/docs",
      "https://example.com/auto",
      "mailto:a@b.c",
    ]);
    for (const a of links) {
      expect(a.getAttribute("target")).toBe("_blank");
      expect(a.getAttribute("rel")?.split(" ")).toEqual(
        expect.arrayContaining(["noopener", "noreferrer"]),
      );
    }
  });

  it("turns unsafe links into plain text", async () => {
    const c = await renderMarkdown(
      "[click](javascript:alert(1)) [data](data:text/html,hi) [rel](./file.rs) [vb](vbscript:x)",
    );
    expect(c.querySelector("a")).toBeNull();
    expect(c.innerHTML).not.toMatch(/javascript:|data:|vbscript:/);
    expect(c.textContent).toContain("click");
    expect(c.textContent).toContain("rel");
  });

  it("never loads images: they become links (or text when unsafe)", async () => {
    const c = await renderMarkdown(
      "![tracker](https://evil.example/pixel.png) ![bad](javascript:alert(1))",
    );
    expect(c.querySelector("img")).toBeNull();
    const a = c.querySelector("a");
    expect(a?.getAttribute("href")).toBe("https://evil.example/pixel.png");
    expect(a?.textContent).toContain("Image: tracker");
    expect(c.textContent).toContain("Image: bad");
    expect(c.innerHTML).not.toContain("javascript:");
  });

  it("renders fenced code through the code block, highlighted lazily", async () => {
    const c = await renderMarkdown("```rust\nfn main() { let x = 1; }\n```");
    const code = c.querySelector("pre code");
    expect(code?.textContent).toBe("fn main() { let x = 1; }");
    await waitFor(() => expect(c.querySelector("pre code span.hljs-keyword")).not.toBeNull());
    expect(c.querySelector("pre")?.dataset.language).toBe("rust");
  });
});

describe("CodeBlock", () => {
  it("leaves very large code unhighlighted, so it cannot freeze the page", async () => {
    const big = "let x = 1;\n".repeat(HIGHLIGHT_LIMIT / 10);
    const { container } = render(<CodeBlock code={big} language="js" />);
    render(<CodeBlock code="let y = 2;" language="js" />);
    // The small block gets highlighted; by then the large one would have been too.
    await waitFor(() =>
      expect(document.querySelector("pre code span.hljs-keyword")).not.toBeNull(),
    );
    expect(container.querySelector("pre span")).toBeNull();
    expect(container.querySelector("pre code")?.textContent).toBe(big);
  });

  it("shows plain text for an unknown language and escapes everything", async () => {
    render(<CodeBlock code={'<script>alert("x")</script>'} language="no-such-language" />);
    const code = screen.getByText('<script>alert("x")</script>');
    expect(code.tagName).toBe("CODE");
    expect(document.querySelector("pre script")).toBeNull();
  });
});
