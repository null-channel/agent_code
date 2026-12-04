// Markdown rendering for untrusted text (agent output). Loaded lazily by `Markdown`.
//
// Safety rules:
// - Raw HTML in the source is dropped (`skipHtml`); nothing is set with innerHTML.
// - Link and image URLs pass `safeUrl`: only absolute http, https and mailto survive.
// - Links open in a new tab with `noopener noreferrer`, so the page cannot reach the app;
//   or, when the embedding application takes links over, it opens them (`UntrustedLink`).
// - Images are never loaded (that would contact a host the agent chose); they become links.

import { Children, isValidElement, type ReactElement, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { CodeBlock } from "../code/CodeBlock";
import { ScrollArea } from "../components/ScrollArea";
import { safeUrl } from "./safe-url";
import { UntrustedLink } from "./UntrustedLink";

function textOf(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join("");
  if (isValidElement(node)) {
    return textOf((node as ReactElement<{ children?: ReactNode }>).props.children);
  }
  return "";
}

const components: Components = {
  a: ({ href, children }) => <UntrustedLink href={href}>{children}</UntrustedLink>,
  img: ({ src, alt }) => {
    const label = alt !== undefined && alt !== "" ? `Image: ${alt}` : "Image";
    return (
      <UntrustedLink href={typeof src === "string" ? src : undefined}>
        <span className="italic">[{label}]</span>
      </UntrustedLink>
    );
  },
  pre: ({ children }) => {
    const child = Children.toArray(children)[0];
    if (!isValidElement(child)) return <pre>{children}</pre>;
    const props = (child as ReactElement<{ className?: string; children?: ReactNode }>).props;
    const language = /language-([\w+#.-]+)/.exec(props.className ?? "")?.[1];
    const code = textOf(props.children).replace(/\n$/, "");
    return <CodeBlock code={code} {...(language !== undefined ? { language } : {})} />;
  },
  // A wide table scrolls sideways in a box of its own, which the keyboard can scroll.
  table: ({ children }) => (
    <ScrollArea label="Table" className="ac-table-scroll">
      <table>{children}</table>
    </ScrollArea>
  ),
};

function urlTransform(url: string): string {
  return safeUrl(url) ?? "";
}

export default function MarkdownImpl({ text }: { readonly text: string }) {
  return (
    <ReactMarkdown
      remarkPlugins={[remarkGfm]}
      skipHtml
      urlTransform={urlTransform}
      components={components}
    >
      {text}
    </ReactMarkdown>
  );
}
