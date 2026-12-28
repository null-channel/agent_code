// Each list occupies space below its own bar. Open lists share the remaining
// height and scroll independently, so all four controls stay within reach.
import { type ReactNode, useId, useLayoutEffect, useRef, useState } from "react";
import { cx } from "../../common/components/cx";
import { Link } from "../../common/components/Link";
import { activateAttrs, rowAttrs } from "../../common/hooks/keys";
import { Icon, type IconName } from "../../common/icons/icons";

export function SidebarBar({
  name,
  icon,
  row,
  open,
  toggle,
  children,
  actions,
  to,
  onNavigate,
}: {
  name: string;
  icon: IconName;
  row: string;
  open: boolean;
  toggle: () => void;
  children: ReactNode;
  actions?: ReactNode;
  to?: string | undefined;
  onNavigate?: (() => void) | undefined;
}) {
  const id = useId();
  const panel = useRef<HTMLDivElement>(null);
  const [mounted, setMounted] = useState(open);

  // Keep the list visible but inert while its space shrinks. A quick reversal
  // cancels cleanup, and reduced motion leaves no transitions to wait for.
  useLayoutEffect(() => {
    if (open) {
      setMounted(true);
      return;
    }
    if (!mounted) return;
    const transitions = panel.current?.getAnimations?.() ?? [];
    if (!transitions.length) {
      setMounted(false);
      return;
    }
    let closing = true;
    void Promise.allSettled(transitions.map((t) => t.finished)).then(() => {
      if (closing) setMounted(false);
    });
    return () => {
      closing = false;
    };
  }, [open, mounted]);
  return (
    <>
      <div
        {...rowAttrs(row, { copy: name })}
        className={cx(
          "@container flex h-12 shrink-0 items-center gap-0.5 border-t border-line px-2",
          open ? "bg-raised" : "bg-surface",
        )}
      >
        <button
          {...activateAttrs}
          type="button"
          aria-expanded={open}
          aria-controls={id}
          onClick={toggle}
          className="@container flex h-9 min-w-0 flex-1 items-center gap-2 rounded-md pl-2 pr-1 text-left text-sm hover:bg-raised focus-visible:outline-2 focus-visible:outline-accent"
        >
          <Icon
            name={icon}
            className={cx("hidden shrink-0 @min-[6.5rem]:block", open && "text-accent")}
          />
          <span className={cx("min-w-0 truncate", open && "font-medium")}>{name}</span>
          <Icon
            name="chevronDown"
            size={14}
            className={cx(
              "shrink-0 text-muted motion-safe:transition-transform",
              !open && "rotate-180",
            )}
          />
        </button>
        {to && (
          <Link
            to={to}
            onClick={onNavigate}
            title={`Open ${name}`}
            aria-label={name}
            className="inline-flex h-8 w-8 items-center justify-center rounded-md text-muted hover:bg-raised hover:text-fg"
          >
            <Icon name="move" size={15} />
          </Link>
        )}
        {actions}
      </div>
      {/* Animate the space below the bar so the heading and list move together. */}
      <div
        ref={panel}
        id={id}
        aria-hidden={!open}
        inert={!open}
        className={cx(
          "basis-0 overflow-y-auto overscroll-contain transition-[flex-grow,min-height] duration-180 ease-out motion-reduce:transition-none",
          open ? "min-h-28 grow" : "min-h-0 grow-0",
        )}
      >
        {(open || mounted) && <div className="py-3">{children}</div>}
      </div>
    </>
  );
}
