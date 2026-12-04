// A code block: plain text at once, highlighted when the highlighter has loaded (only when
// a language is given), with a copy button.

import { useEffect, useState } from "react";
import { IconButton } from "../components/Button";
import { cx } from "../components/cx";
import { ScrollArea } from "../components/ScrollArea";
import { loadHighlighter, type Root, renderHast } from "./highlight";

export interface CodeBlockProps {
  readonly code: string;
  /** A highlight.js language name or alias (`rust`, `ts`, `bash`). */
  readonly language?: string;
  readonly className?: string;
  /** Hide the copy button. */
  readonly noCopy?: boolean;
}

/**
 * Longer code stays plain text: highlighting runs on the main thread and renders a span per
 * token, so a very large block (agent output is untrusted and unbounded) would freeze the page.
 */
export const HIGHLIGHT_LIMIT = 100_000;

export function CodeBlock({ code, language, className, noCopy }: CodeBlockProps) {
  const [tree, setTree] = useState<{ code: string; root: Root } | null>(null);

  useEffect(() => {
    if (language === undefined || language === "" || code.length > HIGHLIGHT_LIMIT) return;
    let live = true;
    loadHighlighter().then(
      (highlight) => {
        if (!live) return;
        const root = highlight(code, language);
        setTree(root === null ? null : { code, root });
      },
      () => {
        // Highlighting is optional; the plain text stays.
      },
    );
    return () => {
      live = false;
    };
  }, [code, language]);

  const highlighted = tree !== null && tree.code === code ? renderHast(tree.root) : null;

  return (
    <div className={cx("ac-code group relative", className)}>
      <ScrollArea
        as="pre"
        label={language !== undefined && language !== "" ? `Code (${language})` : "Code"}
        className="overflow-x-auto rounded-md border border-line bg-raised p-3 font-mono text-[13px] leading-relaxed"
        data-language={language}
      >
        <code>{highlighted ?? code}</code>
      </ScrollArea>
      {noCopy === true ? null : (
        <IconButton
          icon="copy"
          label="Copy code"
          size="sm"
          className="absolute top-1.5 right-1.5 opacity-0 group-hover:opacity-100 focus:opacity-100"
          onClick={() => {
            void navigator.clipboard?.writeText(code).catch(() => {});
          }}
        />
      )}
    </div>
  );
}
