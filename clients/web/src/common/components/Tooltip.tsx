// A tooltip: a short text shown while the wrapped control is hovered or focused, linked to
// it with `aria-describedby`. The text should repeat nothing the control's label says.
// What only hovering showed (a `title`) is shown on keyboard focus with `focusOnly`, which
// leaves the hover to the `title` the element keeps.

import { cloneElement, type FocusEvent, type ReactElement, useId, useState } from "react";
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
}

type FocusHandler = ((e: FocusEvent<HTMLElement>) => void) | undefined;

export function Tooltip({
  text,
  children,
  side = "top",
  focusOnly,
  className,
  align = "center",
}: TooltipProps) {
  const id = useId();
  const [shown, setShown] = useState(false);
  const show = () => setShown(true);
  const hide = () => setShown(false);
  const own = children.props;
  const describedBy = own["aria-describedby"];
  const child = cloneElement(children, {
    "aria-describedby": typeof describedBy === "string" ? `${describedBy} ${id}` : id,
    onFocus: (e: FocusEvent<HTMLElement>) => {
      (own.onFocus as FocusHandler)?.(e);
      show();
    },
    onBlur: (e: FocusEvent<HTMLElement>) => {
      (own.onBlur as FocusHandler)?.(e);
      hide();
    },
  });
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: hover only reveals the tooltip; focus on the child does the same for keyboards.
    <span
      className={cx("relative", className ?? "inline-flex")}
      onMouseEnter={focusOnly === true ? undefined : show}
      onMouseLeave={focusOnly === true ? undefined : hide}
    >
      {child}
      <span
        role="tooltip"
        id={id}
        hidden={!shown}
        className={cx(
          "pointer-events-none absolute z-50 w-max max-w-[80vw] rounded bg-fg px-2 py-1 text-xs break-words text-bg shadow",
          align === "center" ? "left-1/2 -translate-x-1/2" : "left-0",
          side === "top" ? "bottom-full mb-1" : "top-full mt-1",
        )}
      >
        {text}
      </span>
    </span>
  );
}
