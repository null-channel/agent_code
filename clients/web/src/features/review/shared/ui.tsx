// Small pieces every page of this feature uses: a loading line, an error line, a cost with
// its label, and the six numbers as a definition list.

import type { Usage } from "@agentcode/protocol";
import type { ReactNode } from "react";
import {
  formatCost,
  formatUsage,
  USAGE_LABELS,
  USAGE_NOTES,
  type UsageView,
} from "../../../common";
import { errorText, type Loaded } from "./load";

/** The six numbers in display order. */
export const USAGE_ORDER: readonly (keyof UsageView)[] = [
  "tokens",
  "cost",
  "time",
  "turns",
  "changes",
  "context",
];

export function Muted({ children }: { readonly children: ReactNode }) {
  return <p className="text-sm text-muted">{children}</p>;
}

export function ErrorLine({ error }: { readonly error: unknown }) {
  return (
    <p role="alert" className="text-sm text-danger">
      {errorText(error)}
    </p>
  );
}

/** Loading and error lines for a load; renders nothing once it has a value. */
export function LoadState<T>({
  loaded,
  what,
}: {
  readonly loaded: Loaded<T>;
  readonly what: string;
}) {
  if (loaded.state === "loading") {
    return (
      <p role="status" className="text-sm text-muted">
        Loading {what}…
      </p>
    );
  }
  if (loaded.state === "error") return <ErrorLine error={loaded.error} />;
  return null;
}

/**
 * A cost with its label (docs/metrics.md 1.2): `$0.04 reported`, `about $0.04 estimated`,
 * `— not available`, or `about $0.04 at API prices (included in subscription)`.
 */
export function CostText({ usage }: { readonly usage: Usage }) {
  const c = formatCost(usage.cost, usage.billing);
  if (usage.billing === "subscription") {
    return <span data-cost-label={c.label}>{c.text}</span>;
  }
  return (
    <span data-cost-label={c.label}>
      {c.amount} <span className="text-muted">{c.label}</span>
    </span>
  );
}

/** One of the six numbers for a usage record: cost with its label, the others as formatted. */
export function UsageCell({
  usage,
  view,
  name,
}: {
  readonly usage: Usage;
  readonly view: UsageView;
  readonly name: keyof UsageView;
}) {
  if (name === "cost") return <CostText usage={usage} />;
  return <>{view[name]}</>;
}

/** The six numbers as a labelled list, for one session or one turn. */
export function UsageList({
  usage,
  turns,
  label,
}: {
  readonly usage: Usage;
  /** Turns in a total, or null for one turn. */
  readonly turns: number | null;
  readonly label: string;
}) {
  const view = formatUsage(usage, turns);
  return (
    <dl aria-label={label} className="grid grid-cols-1 gap-x-6 gap-y-2 text-sm sm:grid-cols-2">
      {USAGE_ORDER.map((key) => (
        <div key={key} className="min-w-0">
          <dt className="text-xs text-muted">{USAGE_LABELS[key]}</dt>
          <dd className="font-medium" data-usage={key}>
            <UsageCell usage={usage} view={view} name={key} />
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** The notes metrics.md 1.3 asks for wherever a total is shown. */
export function TotalNotes({ mixed }: { readonly mixed: boolean }) {
  return (
    <ul className="list-disc pl-5 text-xs text-muted">
      <li>{USAGE_NOTES.context}</li>
      <li>{USAGE_NOTES.files}</li>
      {mixed ? <li>{USAGE_NOTES.mixed}</li> : null}
      <li>A turn undone by a revert stays counted, because its tokens were spent.</li>
    </ul>
  );
}
