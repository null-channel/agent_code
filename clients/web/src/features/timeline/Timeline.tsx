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

import { withSubagentActivity } from "@agentcode/client";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button, useStore, VirtualList, type VirtualListHandle } from "../../common";
import { paneAttrs } from "../../common/hooks/keys";
import { hasEcho, sessionPrompt } from "../../common/prompt/session-prompt";
import { isAsyncQuestion } from "../../common/requests";
import type { SessionFeatureProps } from "../../extensions/types";
import { type ListRow, type OlderState, RowView } from "./RowView";
import { RunningSubagents } from "./RunningSubagents";
import { isUndone, RowBuilder } from "./rows";
import { scrollerOf, topInView } from "./scroll";
import {
  FullItemStore,
  ItemContext,
  TimelineContext,
  type TimelineState,
  ToggleStore,
} from "./state";
import { useConversationKeys } from "./useConversationKeys";

const WORKING: ListRow = { type: "working", key: "working" };
const NO_TURNS: ReadonlySet<string> = new Set();

/** A row's first guess at its height before it is measured, in px. */
const ESTIMATED_ROW = 72;

/**
 * The timeline slot. Keyed by the session: the frame keeps the slot mounted while the route
 * moves from one session to another, and scrolling, paging and opened parts belong to one
 * session, so the next one starts afresh, at its end.
 */
export function Timeline(props: SessionFeatureProps) {
  return <SessionTimeline key={props.session.id} {...props} />;
}

function SessionTimeline({ view, call, client, session }: SessionFeatureProps) {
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
  const outgoing = sessionPrompt(client, sessionId).outgoing;
  const pending = useStore(outgoing);
  const echoed = pending !== null && hasEcho(view, pending);
  useEffect(() => {
    if (echoed && pending?.accepted && outgoing.getSnapshot() === pending) outgoing.set(null);
  }, [echoed, pending, outgoing]);

  // Keep feedback in the list so it follows the conversation without covering
  // older messages or moving someone who has scrolled up.
  const latest = view.turns.at(-1);
  const quiet =
    view.runningTurn !== null &&
    !view.unreachable &&
    view.openRequests.every(isAsyncQuestion) &&
    (!latest ||
      !withSubagentActivity(latest.items, latest.turn).some((i) => i.status === "in_progress"));
  const tail = useMemo<ListRow | null>(() => {
    if (pending && !echoed) return { type: "outgoing", key: "outgoing", prompt: pending };
    return quiet ? WORKING : null;
  }, [pending, echoed, quiet]);
  const list = useMemo<readonly ListRow[]>(() => {
    if (!view.hasOlder && !tail) return rows;
    const list: ListRow[] = rows[0]?.type === "empty" && tail ? [] : [...rows];
    if (view.hasOlder) list.unshift({ type: "older", key: "older", state: older });
    if (tail) list.push(tail);
    return list;
  }, [view.hasOlder, older, rows, tail]);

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
  const wrapper = useRef<HTMLDivElement>(null);
  const list$ = useRef<VirtualListHandle>(null);
  const [atEnd, setAtEnd] = useState(true);
  // True once the list has scrolled at all (it follows the end first, then the person).
  const scrolledRef = useRef(false);
  // The list reports its first row as shown when it mounts, at scroll position 0, before it
  // has followed the end. That is not the person reaching the top: wait for the first scroll
  // and ask again then, if the first row is still mounted.
  const deferred = useRef(false);
  const onReachStart = useCallback(() => {
    if (paging.failed) return;
    const el = scrollerOf(wrapper.current);
    if (el !== null && !topInView(el, scrolledRef.current)) {
      deferred.current = true;
      return;
    }
    loadOlder();
  }, [loadOlder, paging]);
  useEffect(() => {
    const el = scrollerOf(wrapper.current);
    if (el === null) return;
    const onScroll = () => {
      scrolledRef.current = true;
      if (!deferred.current) return;
      deferred.current = false;
      if (el.querySelector('[data-index="0"]') !== null) onReachStart();
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    // The list may have followed the end before this listened (its layout effects run
    // first): that was its first scroll. Looked at on the next frame, once the list has
    // drawn the rows for where it is.
    const frame = requestAnimationFrame(() => {
      if (el.scrollTop > 0) onScroll();
    });
    return () => {
      cancelAnimationFrame(frame);
      el.removeEventListener("scroll", onScroll);
    };
  }, [onReachStart]);

  const setUndoneOpen = useCallback((turnId: string, open: boolean) => {
    setOpenUndone((prev) => {
      if (prev.has(turnId) === open) return prev;
      const next = new Set(prev);
      if (open) next.add(turnId);
      else next.delete(turnId);
      return next;
    });
  }, []);

  const setAllUndone = useCallback(
    (open: boolean) => {
      setOpenUndone(
        open ? new Set(view.turns.filter((t) => isUndone(t.turn)).map((t) => t.turn.id)) : NO_TURNS,
      );
    },
    [view.turns],
  );
  const keepMounted = useConversationKeys({
    pane: wrapper,
    list: list$,
    rows: list,
    view,
    toggles: perSession.toggles,
    setUndoneOpen,
    setAllUndone,
    loadOlder,
  });

  const state = useMemo<TimelineState>(
    () => ({ toggles: perSession.toggles, full, setUndoneOpen, loadOlder }),
    [perSession, full, setUndoneOpen, loadOlder],
  );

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
      <ItemContext.Provider value={state}>
        <div className="flex h-full min-h-0 flex-col">
          <RunningSubagents view={view} call={call} />
          <div
            ref={wrapper}
            className="relative min-h-0 flex-1"
            data-testid="timeline"
            data-session={sessionId}
            {...paneAttrs("conversation", { primary: true })}
          >
            <VirtualList
              items={list}
              getKey={rowKey}
              renderItem={renderRow}
              estimateSize={ESTIMATED_ROW}
              follow
              onReachStart={onReachStart}
              onAtEndChange={setAtEnd}
              handleRef={list$}
              overscan={8}
              label="Conversation"
              className="h-full pb-4"
              initialRect={INITIAL_RECT}
              pinnedStart={view.hasOlder ? 1 : 0}
              keepMounted={keepMounted}
            />
            {atEnd ? null : (
              <JumpToEnd onClick={() => list$.current?.scrollToEnd()}>
                {running ? "Jump to latest (live)" : "Jump to latest"}
              </JumpToEnd>
            )}
          </div>
        </div>
      </ItemContext.Provider>
    </TimelineContext.Provider>
  );
}

const INITIAL_RECT = { width: 800, height: 800 };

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
