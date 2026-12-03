// The timeline: a session's turns and items, in order, in the shared virtualised list.
//
// - Rows come from the session view through `RowBuilder`, which reuses the rows of
//   unchanged turns and items, and each row is memoised: a streaming delta re-renders the
//   item it grows and nothing else.
// - The list follows the end while the person is there; scrolled up, it stays put and a
//   control jumps back down.
// - With older history on the server, reaching the top loads the next page, keeping the
//   person's place.
// - Open requests are answered on cards drawn by another feature above the composer; the
//   timeline marks where they sit and records answered ones in place.

import {
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Button, VirtualList } from "../../common";
import type { SessionFeatureProps } from "../../extensions/types";
import { type ListRow, type OlderState, RowView } from "./RowView";
import { RowBuilder } from "./rows";
import { scrollerOf, useAtEnd, useKeepPlace } from "./scroll";
import { FullItemStore, TimelineContext, type TimelineState, ToggleStore } from "./state";

const NO_TURNS: ReadonlySet<string> = new Set();

/** A row's first guess at its height before it is measured, in px. */
const ESTIMATED_ROW = 72;

export function Timeline({ view, call, client, session }: SessionFeatureProps) {
  const sessionId = session.id;
  const [openUndone, setOpenUndone] = useState<ReadonlySet<string>>(NO_TURNS);
  const [olderOf, setOlder] = useState<{ id: string; state: OlderState }>({
    id: sessionId,
    state: "idle",
  });
  const older = olderOf.id === sessionId ? olderOf.state : "idle";

  // Per session: the row cache, opened parts, paging, items fetched in full.
  const perSession = useMemo(
    () => ({
      id: sessionId,
      builder: new RowBuilder(),
      toggles: new ToggleStore(),
      paging: { hasOlder: false, busy: false, failed: false, loaded: 0, checked: 0 },
    }),
    [sessionId],
  );
  const full = useMemo(() => new FullItemStore(call, sessionId), [call, sessionId]);

  const rows = useMemo(
    () => perSession.builder.build(view, openUndone),
    [perSession, view, openUndone],
  );
  const list = useMemo<readonly ListRow[]>(
    () => (view.hasOlder ? [{ type: "older", key: "older", state: older }, ...rows] : rows),
    [view.hasOlder, older, rows],
  );

  // Paging: one page at a time; a failure waits for the person to try again.
  const paging = perSession.paging;
  paging.hasOlder = view.hasOlder;
  const loadOlder = useCallback(() => {
    const p = paging;
    if (!p.hasOlder || p.busy) return;
    p.busy = true;
    p.failed = false;
    setOlder({ id: sessionId, state: "loading" });
    client.loadOlder(sessionId).then(
      (more) => {
        p.busy = false;
        // False: nothing older after all; do not ask again by itself.
        if (more) p.loaded += 1;
        setOlder({ id: sessionId, state: "idle" });
      },
      () => {
        p.busy = false;
        p.failed = true;
        setOlder({ id: sessionId, state: "failed" });
      },
    );
  }, [client, sessionId, paging]);
  const onReachStart = useCallback(() => {
    if (!paging.failed) loadOlder();
  }, [loadOlder, paging]);

  const setUndoneOpen = useCallback((turnId: string, open: boolean) => {
    setOpenUndone((prev) => {
      if (prev.has(turnId) === open) return prev;
      const next = new Set(prev);
      if (open) next.add(turnId);
      else next.delete(turnId);
      return next;
    });
  }, []);

  const state = useMemo<TimelineState>(
    () => ({ toggles: perSession.toggles, full, setUndoneOpen, loadOlder }),
    [perSession, full, setUndoneOpen, loadOlder],
  );

  const wrapper = useRef<HTMLDivElement>(null);
  const hasLayout = useHasLayout(wrapper);
  const { atEnd, atEndRef, jumpToEnd } = useAtEnd(wrapper, hasLayout);
  const firstContent = list.find((r) => r.type !== "older")?.key;
  useKeepPlace(wrapper, `${list[0]?.key}|${firstContent}`, atEndRef);

  // After a page has arrived: when the top is still within a screen (everything fits, or
  // the person kept scrolling up), load the next one.
  useEffect(() => {
    if (older !== "idle" || paging.checked === paging.loaded) return;
    paging.checked = paging.loaded;
    const el = scrollerOf(wrapper.current);
    // Only with a layout: a hidden timeline does not page through all its history.
    if (el !== null && el.clientHeight > 0 && el.scrollTop < el.clientHeight) loadOlder();
  });

  const running = view.runningTurn !== null;

  return (
    <TimelineContext.Provider value={state}>
      <div
        ref={wrapper}
        className="relative h-full min-h-0"
        data-testid="timeline"
        data-session={sessionId}
        data-virtual={hasLayout ? "" : undefined}
      >
        {hasLayout ? (
          <VirtualList
            items={list}
            getKey={rowKey}
            renderItem={renderRow}
            estimateSize={ESTIMATED_ROW}
            follow
            onReachStart={onReachStart}
            overscan={8}
            label="Conversation"
            className="h-full pb-4"
            initialRect={INITIAL_RECT}
          />
        ) : (
          <FlatList rows={list} atEndRef={atEndRef} />
        )}
        {atEnd ? null : (
          <JumpToEnd onClick={jumpToEnd}>
            {running ? "Jump to latest (live)" : "Jump to latest"}
          </JumpToEnd>
        )}
      </div>
    </TimelineContext.Provider>
  );
}

const INITIAL_RECT = { width: 800, height: 800 };

/** Rows shown without a virtualiser: the newest ones (see `FlatList`). */
const FLAT_LIMIT = 200;

/**
 * True once the timeline has a height. Without one (a hidden tab, a page without layout)
 * the virtualiser has no viewport and would show no rows at all.
 */
function useHasLayout(wrapper: RefObject<HTMLElement | null>): boolean {
  const [has, setHas] = useState(true);
  useLayoutEffect(() => {
    const el = wrapper.current;
    if (el === null) return;
    const check = () => setHas(el.clientHeight > 0);
    check();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(check);
    observer.observe(el);
    return () => observer.disconnect();
  }, [wrapper]);
  return has;
}

/**
 * The newest rows in a plain scrolling list, for a timeline without a height: bounded, so a
 * long session stays cheap, and the "load earlier" row stays on top.
 */
function FlatList({
  rows,
  atEndRef,
}: {
  readonly rows: readonly ListRow[];
  readonly atEndRef: RefObject<boolean>;
}) {
  const ref = useRef<HTMLElement>(null);
  const shown = useMemo(() => {
    if (rows.length <= FLAT_LIMIT) return rows;
    const top = rows[0]?.type === "older" ? [rows[0]] : [];
    return [...top, ...rows.slice(-FLAT_LIMIT)];
  }, [rows]);
  useLayoutEffect(() => {
    const el = ref.current;
    if (el !== null && atEndRef.current && shown.length > 0) el.scrollTop = el.scrollHeight;
  }, [shown, atEndRef]);
  return (
    <section ref={ref} aria-label="Conversation" className="h-full overflow-y-auto pb-4">
      {shown.map((row) => (
        <RowView key={row.key} row={row} />
      ))}
    </section>
  );
}

function rowKey(row: ListRow): string {
  return row.key;
}

function renderRow(row: ListRow): ReactNode {
  return <RowView row={row} />;
}

function JumpToEnd({
  onClick,
  children,
}: {
  readonly onClick: () => void;
  readonly children: ReactNode;
}) {
  return (
    <div className="pointer-events-none absolute right-0 bottom-3 left-0 flex justify-center">
      <Button
        size="sm"
        variant="secondary"
        icon="chevronDown"
        className="pointer-events-auto shadow-md"
        onClick={onClick}
      >
        {children}
      </Button>
    </div>
  );
}
