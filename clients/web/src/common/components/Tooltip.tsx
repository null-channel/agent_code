// A tooltip: a short text shown while the wrapped control is hovered or focused, linked to
// it with `aria-describedby`. The text should repeat nothing the control's label says.

import { cloneElement, type ReactElement, useId, useState } from "react";
import { cx } from "./cx";

export interface TooltipProps {
  readonly text: string;
  /** One element that can take focus (a button, a link). */
  readonly children: ReactElement<Record<string, unknown>>;
  readonly side?: "top" | "bottom";
}

export function Tooltip({ text, children, side = "top" }: TooltipProps) {
  const id = useId();
  const [shown, setShown] = useState(false);
  const show = () => setShown(true);
  const hide = () => setShown(false);
  const child = cloneElement(children, {
    "aria-describedby": id,
    onFocus: show,
    onBlur: hide,
  });
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: hover only reveals the tooltip; focus on the child does the same for keyboards.
    <span className="relative inline-flex" onMouseEnter={show} onMouseLeave={hide}>
      {child}
      <span
        role="tooltip"
        id={id}
        hidden={!shown}
        className={cx(
          "pointer-events-none absolute left-1/2 z-50 -translate-x-1/2 rounded bg-fg px-2 py-1 text-xs whitespace-nowrap text-bg shadow",
          side === "top" ? "bottom-full mb-1" : "top-full mt-1",
        )}
      >
        {text}
      </span>
    </span>
  );
}
