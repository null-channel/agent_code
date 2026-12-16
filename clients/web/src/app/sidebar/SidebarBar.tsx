// Each list occupies space above its own bar. Open lists share the remaining
// height and scroll independently, so all four controls stay within reach.
import { type ReactNode, useId } from "react";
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
  return (
    <>
      <div id={id} hidden={!open} className="min-h-28 flex-1 overflow-y-auto overscroll-contain">
        {open && <div className="py-3">{children}</div>}
      </div>
      <div
        {...rowAttrs(row, { copy: name })}
        className={cx(
          "flex h-12 shrink-0 items-center gap-0.5 border-t border-line px-2",
          open && "bg-raised/50",
        )}
      >
        <button
          {...activateAttrs}
          type="button"
          aria-expanded={open}
          aria-controls={id}
          onClick={toggle}
          className="flex h-9 min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left text-sm hover:bg-raised focus-visible:outline-2 focus-visible:outline-accent"
        >
          <Icon name={icon} className={cx("shrink-0", open && "text-accent")} />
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
    </>
  );
}
