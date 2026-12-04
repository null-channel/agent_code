// A tooltip: a short text shown while the wrapped control is hovered or has keyboard focus,
// linked to it with `aria-describedby`. The text should repeat nothing the control's label
// says. What only hovering showed (a `title`) is shown on keyboard focus with `focusOnly`,
// which leaves the hover to the `title` the element keeps.
//
// Focus shows it only when the focus is visible (`:focus-visible`): a click already showed
// it by hovering, or has a `title` for that. Hovering and focus are separate reasons to
// show it: the pointer leaving does not hide it while the control keeps keyboard focus.

import {
  cloneElement,
  type FocusEvent,
  type ReactElement,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { focusIsVisible } from "../hooks/modality";
import { cx } from "./cx";

export interface TooltipProps {
  readonly text: string;
  /** One element that can take focus (a button, a link). */
  readonly children: ReactElement<Record<string, unknown>>;
  readonly side?: "top" | "bottom";
  /** Shown on focus only: the element's own `title` already covers hovering. */
  readonly focusOnly?: boolean;
  /** Classes for the wrapper, which is `inline-flex` by default. */
  readonly className?: string;
  /** Centred on the control (default), or from its start edge, for a wide row. */
  readonly align?: "center" | "start";
  /**
   * Drawn fixed over the page rather than inside the wrapper, for a control in a box that
   * scrolls or clips (the sidebar): the text is never cut off by the box and never makes it
   * scroll. It wraps within the window and follows the control as the page scrolls.
   */
  readonly floating?: boolean;
}

type FocusHandler = ((e: FocusEvent<HTMLElement>) => void) | undefined;

/** Space kept between a floating tooltip and the window's edges, in px. */
const EDGE = 8;
/** Space between the control and its tooltip, in px. */
const GAP = 4;

/** Places a floating tooltip next to `anchor`, inside the window. */
function place(
  tip: HTMLElement,
  anchor: Element,
  side: "top" | "bottom",
  align: "center" | "start",
): void {
  const r = anchor.getBoundingClientRect();
  const vw = document.documentElement.clientWidth || window.innerWidth;
  const vh = document.documentElement.clientHeight || window.innerHeight;
  tip.style.maxWidth = `${Math.max(0, vw - 2 * EDGE)}px`;
  const w = tip.offsetWidth;
  const h = tip.offsetHeight;
  const want = align === "start" ? r.left : r.left + r.width / 2 - w / 2;
  const left = Math.max(EDGE, Math.min(want, vw - EDGE - w));
  const below = r.bottom + GAP;
  const above = r.top - GAP - h;
  // On the side asked for, unless it would leave the window and the other side would not.
  let top = side === "bottom" ? below : above;
  if (side === "bottom" && below + h > vh - EDGE && above >= EDGE) top = above;
  if (side === "top" && above < EDGE && below + h <= vh - EDGE) top = below;
  tip.style.left = `${left}px`;
  tip.style.top = `${top}px`;
}

export function Tooltip({
  text,
  children,
  side = "top",
  focusOnly,
  className,
  align = "center",
  floating,
}: TooltipProps) {
  const id = useId();
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const shown = hovered || focused;
  const wrapper = useRef<HTMLSpanElement>(null);
  const tip = useRef<HTMLSpanElement>(null);
  const own = children.props;
  const describedBy = own["aria-describedby"];
  const child = cloneElement(children, {
    "aria-describedby": typeof describedBy === "string" ? `${describedBy} ${id}` : id,
    onFocus: (e: FocusEvent<HTMLElement>) => {
      (own.onFocus as FocusHandler)?.(e);
      if (focusIsVisible(e.currentTarget)) setFocused(true);
    },
    onBlur: (e: FocusEvent<HTMLElement>) => {
      (own.onBlur as FocusHandler)?.(e);
      setFocused(false);
    },
  });

  useLayoutEffect(() => {
    const el = tip.current;
    const anchor = wrapper.current?.firstElementChild;
    if (!shown || floating !== true || el === null || anchor === null || anchor === undefined) {
      return;
    }
    const update = () => place(el, anchor, side, align);
    update();
    // Any box around the control may scroll it away (the capture phase sees them all).
    window.addEventListener("scroll", update, true);
    window.addEventListener("resize", update);
    return () => {
      window.removeEventListener("scroll", update, true);
      window.removeEventListener("resize", update);
    };
  }, [shown, floating, side, align]);

  const hover =
    focusOnly === true
      ? {}
      : {
          onMouseEnter: () => setHovered(true),
          onMouseLeave: () => setHovered(false),
        };
  return (
    <span ref={wrapper} className={cx("relative", className ?? "inline-flex")} {...hover}>
      {child}
      <span
        ref={tip}
        role="tooltip"
        id={id}
        hidden={!shown}
        data-floating={floating === true ? "" : undefined}
        className={cx(
          "pointer-events-none z-50 w-max rounded bg-fg px-2 py-1 text-xs break-words text-bg shadow",
          floating === true
            ? "fixed"
            : cx(
                "absolute max-w-[80vw]",
                align === "center" ? "left-1/2 -translate-x-1/2" : "left-0",
                side === "top" ? "bottom-full mb-1" : "top-full mt-1",
              ),
        )}
      >
        {text}
      </span>
    </span>
  );
}
