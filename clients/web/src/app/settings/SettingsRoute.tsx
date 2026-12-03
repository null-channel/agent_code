// Settings: the frame's own pages plus every feature's, at `#/settings/<page>`.

import { useMemo } from "react";
import { cx } from "../../common/components/cx";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { Link } from "../../common/components/Link";
import { useApp, useConnectionInfo } from "../../common/hooks/app";
import type { ConnectionInfo, SettingsPage } from "../../extensions/types";
import { pathOf } from "../router";
import { BUILTIN_SETTINGS } from "./builtin";

/** Built-in pages first by order, then feature pages; a feature page reusing a built-in id is dropped. */
export function settingsPages(feature: readonly SettingsPage[]): SettingsPage[] {
  const ids = new Set(BUILTIN_SETTINGS.map((p) => p.id));
  return [...BUILTIN_SETTINGS, ...feature.filter((p) => !ids.has(p.id))].sort(
    (a, b) => (a.order ?? 100) - (b.order ?? 100),
  );
}

/** Whether a page is shown for this connection; a page whose check throws is left out. */
export function isVisible(page: SettingsPage, connection: ConnectionInfo | null): boolean {
  if (page.visible === undefined) return true;
  try {
    return page.visible({ connection });
  } catch {
    return false;
  }
}

export function SettingsRoute({ page }: { readonly page: string | undefined }) {
  const { registry } = useApp();
  const connection = useConnectionInfo();
  const all = useMemo(() => settingsPages(registry.settings), [registry.settings]);
  const pages = all.filter((p) => isVisible(p, connection));
  // A page that exists but is left out here says so, instead of showing another page.
  const leftOut =
    page !== undefined && !pages.some((p) => p.id === page) && all.find((p) => p.id === page);
  const current = leftOut ? undefined : (pages.find((p) => p.id === page) ?? pages[0]);
  return (
    <div className="flex h-full min-h-0 flex-col md:flex-row">
      <nav
        aria-label="Settings"
        className="flex shrink-0 gap-1 overflow-x-auto border-b border-line bg-surface p-2 md:w-52 md:flex-col md:border-r md:border-b-0"
      >
        <h1 className="hidden px-2 py-1 text-sm font-semibold md:block">Settings</h1>
        {pages.map((p) => (
          <Link
            key={p.id}
            to={pathOf("settings", p.id)}
            aria-current={p.id === current?.id ? "page" : undefined}
            className={cx(
              "rounded-md px-2 py-1.5 text-sm whitespace-nowrap hover:bg-raised",
              p.id === current?.id && "bg-raised font-medium",
            )}
          >
            {p.title}
          </Link>
        ))}
      </nav>
      <section className="min-h-0 flex-1 overflow-y-auto p-4 md:p-6" aria-label={current?.title}>
        {current !== undefined ? (
          <>
            <h2 className="mb-4 text-lg font-semibold">{current.title}</h2>
            <ErrorBoundary key={current.id} label={`The "${current.title}" page`}>
              <current.component connection={connection} />
            </ErrorBoundary>
          </>
        ) : leftOut ? (
          <p className="text-sm text-muted" data-testid="settings-left-out">
            {connection === null
              ? `The "${leftOut.title}" page needs a connection.`
              : `The "${leftOut.title}" page is not available with this connection.`}
          </p>
        ) : null}
      </section>
    </div>
  );
}
