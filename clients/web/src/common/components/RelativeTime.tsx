// A relative time ("just now", "5m ago") that stays true while it is shown, with the full
// date and time on hover.

import { formatDateTime, formatRelativeTime } from "../format";
import { useNow } from "../hooks/now";

export function RelativeTime({
  ts,
  className,
}: {
  readonly ts: string | null | undefined;
  readonly className?: string;
}) {
  const now = useNow();
  return (
    <time
      dateTime={ts ?? undefined}
      title={ts !== null && ts !== undefined ? formatDateTime(ts) : undefined}
      className={className}
    >
      {formatRelativeTime(ts, now)}
    </time>
  );
}
