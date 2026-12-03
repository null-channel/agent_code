// Markdown for untrusted text. The renderer loads lazily (its own chunk), showing the plain
// text until then. See MarkdownImpl for the safety rules.

import { lazy, Suspense } from "react";
import { cx } from "../components/cx";
import { ErrorBoundary } from "../components/ErrorBoundary";

const MarkdownImpl = lazy(() => import("./MarkdownImpl"));

export interface MarkdownProps {
  readonly text: string;
  readonly className?: string;
}

export function Markdown({ text, className }: MarkdownProps) {
  const plain = <p className="whitespace-pre-wrap">{text}</p>;
  return (
    <div className={cx("ac-markdown min-w-0 break-words", className)}>
      {/* When the renderer's chunk cannot be loaded (or it throws), the plain text stays. */}
      <ErrorBoundary label="Markdown" fallback={plain} resetKeys={[text]}>
        <Suspense fallback={plain}>
          <MarkdownImpl text={text} />
        </Suspense>
      </ErrorBoundary>
    </div>
  );
}

/** Starts loading the Markdown renderer early, for example when a session opens. */
export function preloadMarkdown(): void {
  void import("./MarkdownImpl");
}
