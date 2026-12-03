// Markdown rendering for untrusted text (agent output). Loaded lazily by `Markdown`.
//
// Safety rules:
// - Raw HTML in the source is dropped (`skipHtml`); nothing is set with innerHTML.
// - Link and image URLs pass `safeUrl`: only absolute http, https and mailto survive.
// - Links open in a new tab with `noopener noreferrer`, so the page cannot reach the app.
// - Images are never loaded (that would contact a host the agent chose); they become links.

import { Children, isValidElement, type ReactElement, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { CodeBlock } from "../code/CodeBlock";
import { EXTERNAL_LINK, safeUrl } from "./safe-url";

function SafeLink({ href, children }: { href?: string | undefined; children?: ReactNode }) {
  const url = safeUrl(href);
  if (url === null) return <span data-unsafe-link="">{children}</span>;
  return (
    <a href={url} {...EXTERNAL_LINK}>
      {children}
    </a>
  );
}

function textOf(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join("");
  if (isValidElement(node)) {
    return textOf((node as ReactElement<{ children?: ReactNode }>).props.children);
  }
  return "";
}

const components: Components = {
  a: ({ href, children }) => <SafeLink href={href}>{children}</SafeLink>,
  img: ({ src, alt }) => {
    const label = alt !== undefined && alt !== "" ? `Image: ${alt}` : "Image";
    return (
      <SafeLink href={typeof src === "string" ? src : undefined}>
        <span className="italic">[{label}]</span>
      </SafeLink>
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
