// Text a person is asked to approve, shown exactly: every hidden character (controls, bidi
// controls, zero-width characters, long runs of spaces) as a visible marker, and a block form
// that shows every line, numbered, wrapped instead of cut off at the edge, drawn strictly
// left to right in the order the characters are in, with a line saying how much there is.

import {
  Fragment,
  type ReactNode,
  type RefObject,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { cx } from "../components/cx";
import { countHidden, type HiddenMark, revealPieces } from "./reveal";

function Mark({ mark }: { readonly mark: HiddenMark }) {
  return (
    <mark
      className="mx-px rounded-sm border border-warn/70 bg-warn/15 px-0.5 align-baseline font-mono text-[0.85em] text-warn"
      title={mark.title}
      data-hidden-char={mark.label}
      data-raw={mark.raw}
    >
      <span className="sr-only">hidden character </span>
      {mark.label}
    </mark>
  );
}

function piecesOf(text: string, breaks?: boolean): ReactNode[] {
  return revealPieces(text, { breaks: breaks === true }).map((p, i) =>
    typeof p === "string" ? (
      // biome-ignore lint/suspicious/noArrayIndexKey: pieces have no identity beyond their place.
      <Fragment key={i}>{p}</Fragment>
    ) : (
      // biome-ignore lint/suspicious/noArrayIndexKey: as above.
      <Mark key={i} mark={p} />
    ),
  );
}

/**
 * Inline text with its hidden characters shown as markers. Wrapped in a left-to-right
 * isolate, so text around it cannot reorder it and it cannot reorder the text around it.
 *
 * With `exact`, the text is also drawn strictly left to right in character order
 * (`isolate-override`), for what a person approves: a command, a path, a request's title
 * and description. Without it, right-to-left letters still reorder the neutral characters
 * between them even with no bidirectional control in sight: `cat א > ב` would be drawn as
 * `cat ב < א` and `/srv/אב/גד/x` as `/srv/גד/אב/x`. Prose (a question) is left readable.
 *
 * With `breaks`, for one value (an argument, a name, a path): line breaks and tabs are
 * markers too and spaces are kept as they are, so `a\nb` is not drawn as `a b` and a
 * thousand line breaks are not drawn as one space.
 */
export function Revealed({
  text,
  exact,
  breaks,
  className,
}: {
  readonly text: string;
  readonly exact?: boolean;
  readonly breaks?: boolean;
  readonly className?: string;
}) {
  const nodes = useMemo(() => piecesOf(text, breaks), [text, breaks]);
  return (
    <bdi
      dir="ltr"
      className={cx(
        exact === true ? "[unicode-bidi:isolate-override]" : "[unicode-bidi:isolate]",
        breaks === true && "whitespace-pre-wrap",
        className,
      )}
      data-revealed={exact === true ? "exact" : ""}
    >
      {nodes}
    </bdi>
  );
}

/**
 * Whether the element's content is taller than the element (it scrolls), measured after
 * each change of `content` and whenever the element is resized. A scrolling box whose
 * scrollbar the platform hides (phones, overlay scrollbars) must say that it scrolls.
 */
export function useOverflows(ref: RefObject<HTMLElement | null>, content: unknown): boolean {
  const [over, setOver] = useState(false);
  // biome-ignore lint/correctness/useExhaustiveDependencies: measured again when the content changes.
  useLayoutEffect(() => {
    const el = ref.current;
    if (el === null) return;
    const check = () => setOver(el.scrollHeight > el.clientHeight + 1);
    check();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(check);
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref, content]);
  return over;
}

/** Lines above this are drawn as one block instead of a row each (still all of them). */
const ROW_LIMIT = 5000;

export interface ExactTextProps {
  readonly text: string;
  /** What the text is, for its accessible name: "Command", "Input field url". */
  readonly label: string;
  /** Colour lines starting with `+`, `-` and `@@` (a unified diff). */
  readonly diff?: boolean;
  /** Tailwind max-height class of the scrolling box. Default `max-h-72`. */
  readonly maxHeight?: string;
  readonly className?: string;
}

/** Drawn left to right in character order, whatever the characters' own direction. */
const OVERRIDE = "[direction:ltr] [unicode-bidi:bidi-override]";

const DIFF_LINE: Readonly<Record<string, string>> = {
  "+": "bg-ok/10",
  "-": "bg-danger/10",
  "@": "text-muted",
};

/**
 * A block of text to approve, shown in full: numbered lines, wrapped at the edge (nothing
 * sits beyond a horizontal scroll), hidden characters marked, drawn left to right in
 * character order (`bidi-override`), and a heading saying how many lines and characters
 * there are and how many hidden characters were marked. A long block scrolls; the heading
 * says so.
 */
/** Runs of at least this many blank lines are shown as one row saying how many. */
export const BLANK_LINE_RUN = 3;

/** A line that draws as nothing: empty, or only spaces, tabs and other blank characters. */
const BLANK_LINE = /^[ \t\u00a0\u1680\u2000-\u200a\u202f\u205f\u3000]*$/;

/** One row of an `ExactText`: a line, or a run of blank lines; `n` is its first line's number. */
export type ExactRow =
  | { readonly n: number; readonly line: string }
  | { readonly n: number; readonly blank: number };

/**
 * The rows `lines` are shown as: each line, except that `BLANK_LINE_RUN` or more blank lines
 * in a row become one row saying how many. Thousands of empty lines would otherwise push
 * what follows them out of sight, as a long run of spaces does on one line.
 */
export function exactRows(lines: readonly string[]): ExactRow[] {
  const rows: ExactRow[] = [];
  let i = 0;
  while (i < lines.length) {
    let j = i;
    while (j < lines.length && BLANK_LINE.test(lines[j] ?? "")) j++;
    if (j - i >= BLANK_LINE_RUN && j > i) {
      rows.push({ n: i + 1, blank: j - i });
      i = j;
    } else {
      rows.push({ n: i + 1, line: lines[i] ?? "" });
      i++;
    }
  }
  return rows;
}

function blankMark(row: { readonly n: number; readonly blank: number }): HiddenMark {
  return {
    raw: "",
    label: `${row.blank} blank lines`,
    title: `Lines ${row.n} to ${row.n + row.blank - 1} are empty or hold only blank characters`,
  };
}

export function ExactText({
  text,
  label,
  diff,
  maxHeight = "max-h-72",
  className,
}: ExactTextProps) {
  const lines = useMemo(() => text.split("\n"), [text]);
  const rows = useMemo(() => exactRows(lines), [lines]);
  const hidden = useMemo(() => countHidden(text), [text]);
  const folded = rows.reduce((n, r) => n + ("blank" in r ? r.blank : 0), 0);
  const many = rows.length > ROW_LIMIT;
  const box = useRef<HTMLElement>(null);
  // Long wrapped lines can need scrolling too, with few line breaks.
  const overflows = useOverflows(box, text);
  const facts = [
    `${lines.length} ${lines.length === 1 ? "line" : "lines"}`,
    `${text.length} ${text.length === 1 ? "character" : "characters"}`,
  ];
  return (
    <div className={cx("flex flex-col gap-1", className)} data-exact-text="">
      <p className="flex flex-wrap gap-x-2 text-xs text-muted" data-exact-facts="">
        <span>{facts.join(", ")}</span>
        {rows.length > 12 || overflows ? (
          <span className="font-medium" data-scroll-hint="">
            (scroll the box to see all of it)
          </span>
        ) : null}
        {hidden > 0 ? (
          <span className="font-medium text-warn" data-hidden-count={hidden}>
            {hidden === 1
              ? "1 hidden or control character, marked"
              : `${hidden} hidden or control characters, marked`}
          </span>
        ) : null}
        {folded > 0 ? (
          <span className="font-medium text-warn" data-blank-lines={folded}>
            {folded} blank lines shown as markers
          </span>
        ) : null}
      </p>
      <section
        ref={box}
        aria-label={label}
        className={cx(
          "overflow-y-auto rounded-md border border-line bg-raised font-mono text-xs leading-5",
          maxHeight,
        )}
        dir="ltr"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: the box scrolls; the keyboard must reach it.
        tabIndex={0}
      >
        {text === "" ? (
          <p className="px-2 py-1 text-muted italic">(empty)</p>
        ) : many ? (
          <pre className={cx("p-2 break-all whitespace-pre-wrap", OVERRIDE)}>
            {rows.map((r) => (
              <Fragment key={r.n}>
                {"blank" in r ? <Mark mark={blankMark(r)} /> : piecesOf(r.line)}
                {"\n"}
              </Fragment>
            ))}
          </pre>
        ) : (
          <ol className="py-1" data-line-count={lines.length}>
            {rows.map((r) => (
              <li
                key={r.n}
                className={cx(
                  "flex",
                  diff === true && "line" in r ? DIFF_LINE[r.line[0] ?? ""] : undefined,
                )}
                data-line={r.n}
                data-blank-run={"blank" in r ? r.blank : undefined}
              >
                <span
                  aria-hidden="true"
                  className="w-8 shrink-0 pr-2 text-right text-muted select-none"
                >
                  {r.n}
                </span>
                <span className={cx("min-w-0 flex-1 pr-2 break-all whitespace-pre-wrap", OVERRIDE)}>
                  {"blank" in r ? (
                    <Mark mark={blankMark(r)} />
                  ) : r.line === "" ? (
                    " "
                  ) : (
                    piecesOf(r.line)
                  )}
                </span>
              </li>
            ))}
          </ol>
        )}
      </section>
    </div>
  );
}
