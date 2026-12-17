import type { SessionView } from "@agentcode/client";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { cx, Link, pathOf } from "../../common";
import { PlanLimits, usePlanLimits } from "../../common/components/PlanLimits";
import { Icon } from "../../common/icons/icons";

export function PlanPopover({ view }: { view: SessionView }) {
  const plan = usePlanLimits(view);
  const primary = plan?.limits[0];
  const [open, setOpen] = useState(false);
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const visible = primary !== undefined;

  useLayoutEffect(() => {
    if (!open) return;
    const button = trigger.current;
    const popup = panel.current;
    if (!visible || !button || !popup) {
      setOpen(false);
      return;
    }
    // The prompt can wrap or sit beside a resizable review pane. Keep
    // the panel inside the viewport even on narrow and short screens.
    const position = () => {
      const rect = button.getBoundingClientRect();
      const above = rect.top;
      const below = window.innerHeight - rect.bottom;
      const top = above >= below;
      popup.style.maxHeight = `${Math.max(0, Math.max(above, below) - 16)}px`;
      popup.style.bottom = top ? `${window.innerHeight - above + 6}px` : "auto";
      popup.style.top = top ? "auto" : `${rect.bottom + 6}px`;
      popup.style.left = `${Math.max(8, Math.min(rect.right, window.innerWidth - 8) - popup.offsetWidth)}px`;
    };
    const dismiss = (e: Event) => {
      if (e.target instanceof Node && !button.contains(e.target) && !popup.contains(e.target))
        setOpen(false);
    };
    const onEscape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      setOpen(false);
      button.focus();
    };
    position();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(position);
    observer?.observe(button);
    if (button.parentElement) observer?.observe(button.parentElement);
    window.addEventListener("resize", position);
    document.addEventListener("scroll", position, true);
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("focusin", dismiss);
    document.addEventListener("keydown", onEscape);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", position);
      document.removeEventListener("scroll", position, true);
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("focusin", dismiss);
      document.removeEventListener("keydown", onEscape);
    };
  }, [open, visible]);

  if (!plan || !primary) return null;
  const label = primary.severity === 2 ? primary.status : primary.label;
  return (
    <>
      <button
        ref={trigger}
        aria-label={`Plan · ${primary.name} ${label}`}
        type="button"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        className={cx(
          "inline-flex h-7 min-w-0 items-center gap-1 rounded-md bg-current/5 px-2 text-xs font-medium whitespace-nowrap tabular-nums hover:bg-current/10 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent",
          primary.color,
        )}
        onClick={() => setOpen(!open)}
      >
        <Icon name={primary.severity ? "alert" : "chart"} size={14} />
        Plan · <span className="max-w-24 truncate">{primary.name}</span>
        {label}
        <Icon name="chevronDown" size={12} className={open ? "rotate-180" : ""} />
      </button>
      {open ? (
        <div
          ref={panel}
          id={id}
          className="fixed z-40 w-80 max-w-[calc(100vw-1rem)] overflow-y-auto rounded-lg border border-line bg-surface p-4 shadow-lg"
        >
          <PlanLimits {...plan} compact />
          <Link
            className="mt-3 block border-t border-line pt-2 text-xs font-medium text-accent hover:underline"
            to={pathOf("s", view.sessionId, "usage")}
          >
            View session usage
          </Link>
        </div>
      ) : null}
    </>
  );
}
