import type { RefObject } from "react";
import { cx } from "../../common/components/cx";
import { inputClass } from "../../common/components/Field";
import { Icon } from "../../common/icons/icons";

export function SessionSearch({
  input,
  query,
  onQuery,
  onFocus,
  onLeave,
}: {
  readonly input: RefObject<HTMLInputElement | null>;
  readonly query: string;
  readonly onQuery: (value: string) => void;
  readonly onFocus?: () => void;
  readonly onLeave?: () => void;
}) {
  return (
    <div className="relative">
      <span className="pointer-events-none absolute top-1/2 left-2 -translate-y-1/2 text-muted">
        <Icon name="search" size={14} />
      </span>
      <input
        ref={input}
        type="search"
        aria-label="Search sessions"
        placeholder="Search"
        value={query}
        onChange={(e) => onQuery(e.target.value)}
        onFocus={onFocus}
        onKeyDown={(e) => {
          if (e.key !== "Escape" || e.nativeEvent.isComposing) return;
          if (query === "" && onLeave === undefined) return;
          e.preventDefault();
          if (query !== "") onQuery("");
          else onLeave?.();
        }}
        className={cx(inputClass, "h-7 pl-7")}
      />
    </div>
  );
}
