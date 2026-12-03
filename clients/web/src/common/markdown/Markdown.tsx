// Markdown for untrusted text. The renderer loads lazily (its own chunk), showing the plain
// text until then. See MarkdownImpl for the safety rules.

import { lazy, Suspense } from "react";
import { cx } from "../components/cx";

const MarkdownImpl = lazy(() => import("./MarkdownImpl"));

export interface MarkdownProps {
  readonly text: string;
  readonly className?: string;
}

export function Markdown({ text, className }: MarkdownProps) {
  return (
    <div className={cx("ac-markdown min-w-0 break-words", className)}>
      <Suspense fallback={<p className="whitespace-pre-wrap">{text}</p>}>
        <MarkdownImpl text={text} />
      </Suspense>
    </div>
  );
}

/** Starts loading the Markdown renderer early, for example when a session opens. */
export function preloadMarkdown(): void {
  void import("./MarkdownImpl");
}
