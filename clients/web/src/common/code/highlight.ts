// Syntax highlighting, loaded on first use: lowlight (highlight.js grammars, common
// languages) in its own chunk. The result is a HAST tree of spans and text, rendered as
// React elements: no HTML strings, no innerHTML.

import type { createLowlight } from "lowlight";
import { createElement, type ReactNode } from "react";

/** A highlighted tree (HAST), as lowlight returns it. */
export type Root = ReturnType<ReturnType<typeof createLowlight>["highlight"]>;
type RootContent = Root["children"][number];
type Element = Extract<RootContent, { type: "element" }>;

/** Highlights `code` in `language`; null when the language is unknown. */
export type Highlighter = (code: string, language: string) => Root | null;

let loading: Promise<Highlighter> | null = null;

/** Loads the highlighter once. */
export function loadHighlighter(): Promise<Highlighter> {
  loading ??= import("lowlight").then(({ common, createLowlight }) => {
    const lowlight = createLowlight(common);
    return (code: string, language: string) => {
      const lang = language.toLowerCase();
      if (!lowlight.registered(lang)) return null;
      try {
        return lowlight.highlight(lang, code);
      } catch {
        return null;
      }
    };
  });
  return loading;
}

function classOf(el: Element): string | undefined {
  const c = el.properties?.className;
  if (Array.isArray(c)) return c.map(String).join(" ");
  return typeof c === "string" ? c : undefined;
}

function renderNode(node: RootContent, key: number): ReactNode {
  if (node.type === "text") return node.value;
  if (node.type === "element") {
    // lowlight produces only spans; anything else is rendered as its text.
    const children = node.children.map(renderNode);
    if (node.tagName !== "span") return children;
    return createElement("span", { key, className: classOf(node) }, ...children);
  }
  return null;
}

/** Renders a highlighted tree as React nodes. */
export function renderHast(root: Root): ReactNode[] {
  return root.children.map(renderNode);
}
