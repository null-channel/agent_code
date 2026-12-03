// Small pieces shared by the timeline's rows: a copy button, the "shortened" mark, a status
// label for items, and a disclosure button.

import type { ItemStatus } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { cx, Icon, IconButton } from "../../common";

/** Copies `text`; says so for a moment. */
export function CopyButton({
  text,
  label,
  className,
}: {
  readonly text: string;
  readonly label: string;
  readonly className?: string;
}) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(t);
  }, [copied]);
  return (
    <IconButton
      icon={copied ? "check" : "copy"}
      label={copied ? "Copied" : label}
      size="sm"
      className={className}
      onClick={() => {
        const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
        if (clip === undefined) return;
        clip.writeText(text).then(
          () => setCopied(true),
          () => {},
        );
      }}
    />
  );
}

/** Marks content the server shortened when storing it (head and tail kept). */
export function Shortened({ what }: { readonly what: string }) {
  return (
    <p className="mt-1 text-xs text-warn" data-shortened="">
      Shortened: the server kept the start and the end of this {what}.
    </p>
  );
}

const ITEM_STATUS: Readonly<Record<string, string>> = {
  in_progress: "Running",
  completed: "Done",
  failed: "Failed",
  cancelled: "Cancelled",
};

const ITEM_STATUS_CLASS: Readonly<Record<string, string>> = {
  in_progress: "text-accent",
  completed: "text-muted",
  failed: "text-danger",
  cancelled: "text-warn",
};

/** A label for an item status; an unknown status is shown as it is. */
export function itemStatusLabel(status: ItemStatus): string {
  return ITEM_STATUS[status] ?? status;
}

export function ItemStatusText({ status }: { readonly status: ItemStatus }) {
  return (
    <span
      className={cx("shrink-0 text-xs", ITEM_STATUS_CLASS[status] ?? "text-muted")}
      data-status={status}
    >
      {itemStatusLabel(status)}
    </span>
  );
}

/** A byte count for people: `812 B`, `12.4 kB`, `3.1 MB`. */
export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "";
  if (n < 1000) return `${Math.round(n)} B`;
  if (n < 1_000_000) return `${(n / 1000).toFixed(1)} kB`;
  return `${(n / 1_000_000).toFixed(1)} MB`;
}

/** A chevron that turns when open, for disclosure buttons. */
export function Chevron({ open }: { readonly open: boolean }) {
  return <Icon name={open ? "chevronDown" : "chevronRight"} size={14} className="shrink-0" />;
}
