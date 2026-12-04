// A box that scrolls (tool output, a code block, a wide table) and that the keyboard can
// scroll: while its content does not fit, it is a Tab stop named `label`, so the arrow keys,
// Page Up and Down, Home and End move it. A box whose content fits adds no Tab stop.

import { createElement, type HTMLAttributes, type ReactNode, useRef } from "react";
import { useScrollArea } from "../hooks/scroll-area";
import { cx } from "./cx";

export interface ScrollAreaProps extends HTMLAttributes<HTMLElement> {
  /** The element drawn: a `div` (default) or a `pre`. */
  readonly as?: "div" | "pre";
  /** What the box holds, for its name while it is a Tab stop: "Terminal output". */
  readonly label: string;
  readonly children?: ReactNode;
  readonly [data: `data-${string}`]: string | undefined;
}

/** The focus ring of a scrolling box: drawn inside, so a box at an edge shows it whole. */
export const SCROLL_FOCUS =
  "focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent";

export function ScrollArea({ as = "div", label, className, children, ...rest }: ScrollAreaProps) {
  const ref = useRef<HTMLElement>(null);
  const props = useScrollArea(ref, label);
  return createElement(
    as,
    { ...rest, ...props, ref, className: cx(className, SCROLL_FOCUS) },
    children,
  );
}
