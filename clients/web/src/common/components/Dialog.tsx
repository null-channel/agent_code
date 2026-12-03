// A modal dialog: rendered over the page, closed by Escape, the close button or a click on
// the backdrop. Focus moves into it on open (to the first field, or the dialog itself) and
// back to where it was on close; Tab stays inside. Dialogs stack: one opened from another
// (the trust dialog from the new-session dialog) takes the keys until it closes. A body
// taller than the dialog scrolls, and says so while more of it is below: platforms that hide
// scrollbars (phones, overlay scrollbars) would not.

import {
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { IconButton } from "./Button";
import { cx } from "./cx";

export interface DialogProps {
  readonly open: boolean;
  readonly onClose: () => void;
  readonly title: string;
  /** One line under the title. */
  readonly description?: string;
  readonly children?: ReactNode;
  /** Buttons at the bottom, right-aligned. */
  readonly footer?: ReactNode;
  readonly className?: string;
  /** A wider panel from `sm` up, for long content such as a configuration to review. */
  readonly wide?: boolean;
}

/**
 * Whether the scrolling element has content below what it shows, measured on scroll and
 * whenever it or its content changes size. `check` measures again on demand.
 */
function useMoreBelow(
  box: RefObject<HTMLElement | null>,
  content: RefObject<HTMLElement | null>,
  open: boolean,
): { more: boolean; check: () => void } {
  const [more, setMore] = useState(false);
  const check = useCallback(() => {
    const el = box.current;
    if (el === null) return;
    setMore(el.scrollHeight - el.scrollTop - el.clientHeight > 1);
  }, [box]);
  useLayoutEffect(() => {
    if (!open) return;
    check();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(check);
    if (box.current !== null) observer.observe(box.current);
    if (content.current !== null) observer.observe(content.current);
    return () => observer.disconnect();
  }, [open, box, content, check]);
  return { more, check };
}

/** Open dialogs, oldest first; only the last one answers keys. */
const stack: object[] = [];

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

export function Dialog({
  open,
  onClose,
  title,
  description,
  children,
  footer,
  className,
  wide,
}: DialogProps) {
  const titleId = useId();
  const descId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const body = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const { more, check } = useMoreBelow(body, inner, open);

  useEffect(() => {
    if (!open) return;
    const before = document.activeElement as HTMLElement | null;
    const el = panel.current;
    const self = {};
    stack.push(self);
    const first = el?.querySelector<HTMLElement>(
      "input:not([disabled]), select:not([disabled]), textarea:not([disabled])",
    );
    (first ?? el)?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (stack[stack.length - 1] !== self) return;
      if (e.key === "Escape") {
        e.stopPropagation();
        onCloseRef.current();
        return;
      }
      if (e.key !== "Tab" || el === null) return;
      const items = Array.from(el.querySelectorAll<HTMLElement>(FOCUSABLE));
      if (items.length === 0) return;
      const firstItem = items[0] as HTMLElement;
      const lastItem = items[items.length - 1] as HTMLElement;
      if (e.shiftKey && document.activeElement === firstItem) {
        e.preventDefault();
        lastItem.focus();
      } else if (!e.shiftKey && document.activeElement === lastItem) {
        e.preventDefault();
        firstItem.focus();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      const at = stack.indexOf(self);
      if (at >= 0) stack.splice(at, 1);
      before?.focus?.();
    };
  }, [open]);

  if (!open) return null;
  return createPortal(
    <div className="fixed inset-0 z-50 flex items-end justify-center sm:items-center">
      <div
        className="absolute inset-0 bg-black/40"
        aria-hidden="true"
        onClick={() => onCloseRef.current()}
      />
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={description !== undefined ? descId : undefined}
        tabIndex={-1}
        className={cx(
          "relative z-10 flex max-h-[90dvh] w-full flex-col rounded-t-xl border border-line bg-surface shadow-xl outline-none sm:rounded-xl",
          wide === true ? "sm:max-w-2xl" : "sm:max-w-lg",
          className,
        )}
      >
        <div className="flex items-start justify-between gap-2 border-b border-line px-4 py-3">
          <div>
            <h2 id={titleId} className="text-base font-semibold">
              {title}
            </h2>
            {description !== undefined ? (
              <p id={descId} className="mt-0.5 text-sm text-muted">
                {description}
              </p>
            ) : null}
          </div>
          <IconButton icon="close" label="Close" size="sm" onClick={() => onCloseRef.current()} />
        </div>
        <div
          ref={body}
          className="min-h-0 overflow-y-auto px-4 py-3"
          onScroll={check}
          data-dialog-body=""
        >
          <div ref={inner}>{children}</div>
        </div>
        {more ? (
          <button
            type="button"
            className="flex items-center justify-center gap-1 border-t border-line bg-raised px-4 py-1 text-xs text-muted hover:text-fg"
            onClick={() => {
              const el = body.current;
              if (el !== null) el.scrollTop += Math.max(40, el.clientHeight - 40);
              check();
            }}
            data-testid="dialog-more-below"
          >
            More below: scroll down
          </button>
        ) : null}
        {footer !== undefined ? (
          <div className="flex flex-wrap justify-end gap-2 border-t border-line px-4 py-3">
            {footer}
          </div>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}
