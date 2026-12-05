// The turns behind a usage total, from `usage/turns`: one row per turn (or background model
// call), newest first, paged, with an export of the rows loaded.

import type { UsageRow } from "@agentcode/protocol";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  Button,
  cx,
  DASH,
  formatDateTime,
  formatUsage,
  IconButton,
  isTextField,
  SCROLL_FOCUS,
  ScrollArea,
  USAGE_LABELS,
  useFocusRescue,
  wouldLeaveTrap,
} from "../../../common";
import { paneAttrs, rowAttrs } from "../../../common/hooks/keys";
import { own } from "../../../common/lookup";
import type { Call } from "../../../extensions/types";
import { ErrorLine, USAGE_ORDER, UsageCell } from "../shared/ui";
import { download, toJson, turnRowsToCsv } from "./export";
import { type DrillDown, intersect } from "./period";
import { serverDayBounds } from "./server-day";
import { TURNS_PANE } from "./usage-keys";

/** Rows asked for per page. */
export const TURNS_PAGE = 50;

const PURPOSES: Readonly<Record<string, string>> = {
  turn: "Turn",
  title: "Session title",
  compaction: "Compaction",
};

/** A label for why a row's model calls were made; an unknown purpose is shown as it is. */
export function purposeLabel(purpose: string): string {
  return own(PURPOSES, purpose) ?? purpose;
}

interface Page {
  readonly key: string;
  readonly rows: readonly UsageRow[];
  readonly cursor: string | undefined;
}

export function TurnsPanel({
  call,
  title,
  drill,
  sessionName,
  agentName,
  onClose,
  returnFocus,
  focusRequest,
  generation = 0,
}: {
  /** Changed to load the rows again. */
  readonly generation?: number;
  readonly call: Call;
  /** What the rows are behind, for the heading: `Turns behind Mock Agent`. */
  readonly title: string;
  readonly drill: DrillDown;
  readonly sessionName: (id: string) => string;
  readonly agentName: (id: string) => string;
  readonly onClose: () => void;
  /**
   * Where the focus goes when the panel closes with the focus in it. Default: what had the
   * focus when the panel opened (the row that opened it).
   */
  readonly returnFocus?: () => HTMLElement | null;
  /**
   * Set to true by the opener's action (a person opening the panel, or choosing other turns
   * for it); the panel then takes the focus once and sets it back to false.
   */
  readonly focusRequest?: { current: boolean };
}) {
  const key = `${generation}:${JSON.stringify(drill)}`;
  // The key shown now: an answer for another key (a page asked for before the drill-down
  // changed) is dropped.
  const current = useRef(key);
  current.current = key;
  const [page, setPage] = useState<Page | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);

  // What `usage/turns` is asked: the drill-down, with a server day turned into its bounds.
  const query = useRef<Omit<DrillDown, "withoutModel" | "serverDay" | "turnId"> | null>(null);

  const fetchPage = (cursor: string | undefined, prev: readonly UsageRow[]) => {
    setBusy(true);
    setError(null);
    let live = true;
    const { withoutModel, turnId } = drill;
    const params = query.current ?? {};
    call("usage/turns", {
      ...params,
      limit: TURNS_PAGE,
      ...(cursor !== undefined ? { cursor } : {}),
    }).then(
      (r) => {
        if (!live || current.current !== key) return;
        const items = r.items.filter(
          (x) =>
            (withoutModel !== true ||
              x.model === undefined ||
              x.model === null ||
              x.model === "") &&
            (turnId === undefined || x.turn_id === turnId),
        );
        setPage({ key, rows: [...prev, ...items], cursor: r.next_cursor ?? undefined });
        setBusy(false);
      },
      (e: unknown) => {
        if (!live || current.current !== key) return;
        setError(e);
        setBusy(false);
      },
    );
    return () => {
      live = false;
    };
  };

  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` captures `drill`.
  useEffect(() => {
    setPage(null);
    const { withoutModel: _w, turnId: _t, serverDay, ...params } = drill;
    if (serverDay === undefined) {
      query.current = params;
      return fetchPage(undefined, []);
    }
    // The server's own day: its bounds first, from the server.
    query.current = null;
    setBusy(true);
    setError(null);
    let live = true;
    let stop: (() => void) | undefined;
    serverDayBounds(call, serverDay, params.filter).then(
      (day) => {
        if (!live || current.current !== key) return;
        const { since: _s, until: _u, ...rest } = params;
        query.current = { ...rest, ...intersect(params, day ?? {}) };
        stop = fetchPage(undefined, []);
      },
      (e: unknown) => {
        if (!live || current.current !== key) return;
        setError(e);
        setBusy(false);
      },
    );
    return () => {
      live = false;
      stop?.();
    };
  }, [key]);

  // A person opening the panel (or showing other turns in it) moves the focus into it: the
  // opener sets `focusRequest`, and the panel takes the focus once. Nothing else does: not
  // the drill-down changing as a date is typed, not a remount on reconnecting, and never
  // out of a text field or an open dialog or drawer. Closing it with the focus inside hands
  // the focus back to what opened it. A button in it that goes away ("Load older turns"
  // once there are no more) leaves the focus on the panel.
  const section = useRef<HTMLElement | null>(null);
  const opener = useRef<HTMLElement | null>(null);
  const back = useRef(returnFocus);
  back.current = returnFocus;
  const rescue = useFocusRescue<HTMLElement>((unmounting) => {
    if (!unmounting) section.current?.focus();
    else (back.current?.() ?? opener.current)?.focus();
  });
  const sectionRef = useCallback(
    (el: HTMLElement | null) => {
      section.current = el;
      rescue(el);
    },
    [rescue],
  );
  const mounted = useRef(false);
  useEffect(() => {
    const first = !mounted.current;
    mounted.current = true;
    const asked = focusRequest?.current === true;
    if (!first && !asked) return;
    const active = document.activeElement;
    if (active instanceof HTMLElement && section.current?.contains(active) !== true) {
      opener.current = active;
    }
    if (!asked || focusRequest === undefined) return;
    focusRequest.current = false;
    if (isTextField(active) || wouldLeaveTrap(section.current)) return;
    section.current?.focus();
  });

  const rows = page?.key === key ? page.rows : [];
  const more = page?.key === key ? page.cursor : undefined;
  const stamp = new Date().toISOString().slice(0, 10);

  return (
    <section
      ref={sectionRef}
      aria-label={title}
      tabIndex={-1}
      className="flex flex-col gap-2 rounded-md border border-line p-3 outline-none focus-visible:ring-2 focus-visible:ring-accent"
      {...paneAttrs(TURNS_PANE)}
    >
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="flex-1 text-sm font-semibold">{title}</h2>
        <Button
          size="sm"
          disabled={rows.length === 0}
          onClick={() => download(`usage-turns-${stamp}.csv`, turnRowsToCsv(rows), "text/csv")}
        >
          Export turns as CSV
        </Button>
        <Button
          size="sm"
          disabled={rows.length === 0}
          onClick={() => download(`usage-turns-${stamp}.json`, toJson(rows), "application/json")}
        >
          Export turns as JSON
        </Button>
        <IconButton icon="close" label="Close the turns" size="sm" onClick={onClose} />
      </div>
      {error !== null ? <ErrorLine error={error} /> : null}
      <ScrollArea label="Turns" className="overflow-x-auto">
        <table className="w-full text-left text-xs" aria-label="Turns">
          <thead className="text-muted">
            <tr>
              <th scope="col" className="px-2 py-1 font-medium">
                Started
              </th>
              <th scope="col" className="px-2 py-1 font-medium">
                Session
              </th>
              <th scope="col" className="px-2 py-1 font-medium">
                Agent
              </th>
              <th scope="col" className="px-2 py-1 font-medium">
                Model
              </th>
              <th scope="col" className="px-2 py-1 font-medium">
                For
              </th>
              {USAGE_ORDER.map((c) => (
                <th key={c} scope="col" className="px-2 py-1 font-medium whitespace-nowrap">
                  {USAGE_LABELS[c]}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((r, i) => {
              const view = formatUsage(r.usage, null);
              return (
                <tr
                  // biome-ignore lint/suspicious/noArrayIndexKey: background rows have no id.
                  key={`${r.turn_id ?? "bg"}:${r.started_at}:${i}`}
                  className={cx("border-t border-line align-top", SCROLL_FOCUS)}
                  data-turn={r.turn_id ?? ""}
                  {...rowAttrs(`row:${i}`)}
                >
                  <td className="px-2 py-1 whitespace-nowrap">{formatDateTime(r.started_at)}</td>
                  <td className="px-2 py-1">{sessionName(r.session_id)}</td>
                  <td className="px-2 py-1">{agentName(r.agent_id)}</td>
                  <td className="px-2 py-1 font-mono">{r.model ?? DASH}</td>
                  <td className="px-2 py-1">{purposeLabel(r.purpose)}</td>
                  {USAGE_ORDER.map((c) => (
                    <td key={c} className="px-2 py-1" data-usage={c}>
                      <UsageCell usage={r.usage} view={view} name={c} />
                    </td>
                  ))}
                </tr>
              );
            })}
          </tbody>
        </table>
      </ScrollArea>
      {busy ? (
        <p role="status" className="text-xs text-muted">
          Loading turns…
        </p>
      ) : null}
      {!busy && page?.key === key && rows.length === 0 ? (
        <p className="text-xs text-muted">No turns.</p>
      ) : null}
      {/* Kept while the next page loads, so the focus stays on it. */}
      {more !== undefined ? (
        <div>
          <Button
            size="sm"
            aria-disabled={busy}
            onClick={() => {
              if (!busy) fetchPage(more, rows);
            }}
          >
            Load older turns
          </Button>
        </div>
      ) : null}
    </section>
  );
}
