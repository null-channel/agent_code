// Settings: the frame's own pages plus every feature's, at `#/settings/<page>`. With the Vim
// keys on, the list of pages is a pane (`settings-pages`) and the page shown is another
// (`settings-page`), whose rows each page marks around its controls: `j` `k` in the list,
// `l` into the page (opening the page under the cursor first), `h` back.

import { useEffect, useMemo, useRef } from "react";
import { cx } from "../../common/components/cx";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { Link } from "../../common/components/Link";
import { PanelDivider } from "../../common/components/PanelDivider";
import { useApp, useConnectionInfo } from "../../common/hooks/app";
import { tabbables } from "../../common/hooks/focus";
import {
  defineKeys,
  KEY_ATTRS,
  paneAttrs,
  rowAttrs,
  useKeyEngine,
  useKeys,
} from "../../common/hooks/keys";
import type { ConnectionInfo, SettingsPage } from "../../extensions/types";
import { navigate, pathOf } from "../router";
import { BUILTIN_SETTINGS } from "./builtin";

export const SETTINGS_KEYS = defineKeys({
  section: "Settings",
  keys: { l: "Open the page under the cursor and move into it" },
});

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
  const list = useRef<HTMLElement>(null);
  const section = useRef<HTMLElement>(null);
  // `l` on another page: once it is shown, the focus goes into it.
  const entering = useRef<string | null>(null);
  const currentId = current?.id;
  const engine = useKeyEngine();
  useEffect(() => {
    if (entering.current === null || entering.current !== currentId) return;
    entering.current = null;
    const el = section.current;
    if (el === null) return;
    // The page's first row, else (a page without rows) its first control.
    if (el.querySelector(`[${KEY_ATTRS.row}]`) !== null) engine.enterPane(el);
    else tabbables(el)[0]?.focus({ preventScroll: true });
  }, [currentId, engine]);

  useKeys(
    SETTINGS_KEYS,
    {
      keys: {
        l: ({ row }) => {
          const id = row?.getAttribute(KEY_ATTRS.row) ?? null;
          if (id === null || id === currentId) return false;
          entering.current = id;
          navigate(pathOf("settings", id));
          return true;
        },
      },
    },
    { scope: list },
  );

  return (
    <div className="flex h-full min-h-0 flex-col md:flex-row">
      <nav
        id="settings-pages"
        ref={list}
        aria-label="Settings"
        className="flex shrink-0 gap-1 overflow-x-auto border-b border-line bg-surface p-2 md:w-[var(--panel-settings,13rem)] md:flex-col md:border-r md:border-b-0"
        {...paneAttrs("settings-pages")}
      >
        <h1 className="hidden px-2 py-1 text-sm font-semibold md:block">Settings</h1>
        {pages.map((p) => (
          <div key={p.id} className="flex shrink-0" {...rowAttrs(p.id, { copy: p.title })}>
            <Link
              to={pathOf("settings", p.id)}
              aria-current={p.id === current?.id ? "page" : undefined}
              className={cx(
                "flex-1 rounded-md px-2 py-1.5 text-sm whitespace-nowrap hover:bg-raised",
                p.id === current?.id && "bg-raised font-medium",
              )}
            >
              {p.title}
            </Link>
          </div>
        ))}
      </nav>
      <PanelDivider
        panel="settings"
        controls="settings-pages"
        label="Resize settings navigation"
        edge="right"
        minPx={128}
        maxPercent={45}
        className="hidden md:block"
      />
      <section
        ref={section}
        className="min-h-0 flex-1 overflow-y-auto p-4 md:p-6"
        aria-label={current?.title}
        {...paneAttrs("settings-page", { primary: true })}
      >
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
