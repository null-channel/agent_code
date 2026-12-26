import {
  type AgentClient,
  emptyView,
  getItem,
  type SessionStore,
  ValueStore,
} from "@agentcode/client";
import type { Request, Resolution, SessionId, TurnId } from "@agentcode/protocol";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { hasCapability } from "../../common/hooks/capabilities";
import { Icon } from "../../common/icons/icons";
import { describeError } from "../../features/composer/errors";
import { RowBuilder } from "../../features/timeline/rows";
import { Composer } from "./Composer";
import { onCurrentConnection } from "./connection";
import { RequestCard } from "./Requests";
import { TimelineRow } from "./Timeline";
import "./chat.css";
import "./requests.css";
import "./composer.css";

export interface ChatProps {
  readonly generation?: number;
  readonly client: AgentClient;
  readonly sessionId: SessionId;
  readonly online: boolean;
  readonly canOperate: boolean;
}

function useSession(client: AgentClient, id: SessionId, generation: number) {
  const [active, setActive] = useState<{ client: AgentClient; store: SessionStore } | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: Manual sync renews the subscription without remounting the draft.
  useEffect(() => {
    const store = client.session(id, { turns: 20 });
    setActive({ client, store });
    return () => client.releaseSession(id);
  }, [client, id, generation]);
  const empty = useMemo(() => new ValueStore(emptyView(id)), [id]);
  const store = active?.client === client && active.store.sessionId === id ? active.store : empty;
  const view = useSyncExternalStore(store.subscribe, store.getSnapshot);
  return { store, view };
}

const END_SLACK = 64;

export function Chat({ client, sessionId, online, canOperate, generation = 0 }: ChatProps) {
  const { store, view } = useSession(client, sessionId, generation);
  const [builder] = useState(() => new RowBuilder());
  const [undone, setUndone] = useState<ReadonlySet<string>>(() => new Set());
  const rows = builder.build(view, undone);

  const viewport = useRef<HTMLElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const follows = useRef(true);
  const [away, setAway] = useState(false);
  const [paging, setPaging] = useState(false);
  const pagingNow = useRef(false);
  const [pageError, setPageError] = useState<string | null>(null);
  const anchor = useRef<{ element: HTMLElement; top: number; scrollTop: number } | null>(null);

  const [interrupting, setInterrupting] = useState<TurnId | null>(null);
  const [interruptError, setInterruptError] = useState<string | null>(null);
  const live = online && view.sync === "synced" && view.error === null && view.unreachable === null;
  const running = view.runningTurn?.id ?? null;
  const stopping = running !== null && interrupting === running;
  const canEdit = canOperate && view.status !== "closed" && view.error === null;
  const steerTarget =
    view.status === "running" && hasCapability(view.capabilities, "steer") ? running : null;
  const canStart = running === null && (view.status === "idle" || view.status === "error");
  const canSend = live && canEdit && !stopping && (canStart || steerTarget !== null);
  const canInterrupt =
    live && canEdit && running !== null && (view.status === "running" || view.status === "waiting");
  const requestCount = view.openRequests.length;

  const follow = useCallback(() => {
    follows.current = true;
    setAway(false);
    if (viewport.current !== null) viewport.current.scrollTop = viewport.current.scrollHeight;
  }, []);
  const toggleUndone = useCallback((id: TurnId) => {
    setUndone((before) => {
      const next = new Set(before);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  // Keep following through content reflow, including Markdown loading and the keyboard resizing the viewport.
  useLayoutEffect(() => {
    const box = viewport.current;
    if (typeof ResizeObserver === "undefined" || box === null || content.current === null) return;
    const observer = new ResizeObserver(() => {
      if (follows.current && !pagingNow.current) follow();
    });
    observer.observe(box);
    observer.observe(content.current);
    return () => observer.disconnect();
  }, [follow]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: New rows and requests change the scroll height.
  useLayoutEffect(() => {
    if (paging) return;
    const box = viewport.current;
    const held = anchor.current;
    anchor.current = null;
    if (held !== null && box !== null && held.element.isConnected) {
      const top = held.element.getBoundingClientRect().top;
      box.scrollTop += top - held.top + (box.scrollTop - held.scrollTop);
    } else if (follows.current) follow();
  }, [paging, rows, requestCount, follow]);

  const onScroll = () => {
    const box = viewport.current;
    if (box === null || anchor.current !== null) return;
    const nearEnd = box.scrollHeight - box.clientHeight - box.scrollTop <= END_SLACK;
    follows.current = nearEnd;
    setAway(!nearEnd);
  };

  const loadOlder = async () => {
    const box = viewport.current;
    if (box === null || !live || pagingNow.current) return;
    pagingNow.current = true;
    setPageError(null);
    setPaging(true);
    try {
      // Capture the reading position just before the page is applied to the subscribed view.
      const item = Array.from(box.querySelectorAll<HTMLElement>("[data-mchat-row]")).find(
        (element) => element.getBoundingClientRect().bottom > box.getBoundingClientRect().top,
      );
      if (item !== undefined) {
        anchor.current = {
          element: item,
          top: item.getBoundingClientRect().top,
          scrollTop: box.scrollTop,
        };
      }
      await onCurrentConnection(client, (options) => client.loadOlder(sessionId, 40, options));
    } catch (cause) {
      setPageError(describeError(cause));
    } finally {
      pagingNow.current = false;
      setPaging(false);
    }
  };

  const interrupt = async () => {
    if (
      !canInterrupt ||
      running === null ||
      stopping ||
      store.getSnapshot().runningTurn?.id !== running
    )
      return;
    setInterrupting(running);
    setInterruptError(null);
    try {
      const result = await onCurrentConnection(client, (options) =>
        client.call("turn/interrupt", { session_id: sessionId }, options),
      );
      if (result.turn_id !== running) setInterrupting(null);
    } catch (_cause) {
      setInterrupting(null);
      setInterruptError("Could not confirm the stop. Check whether the turn is still running.");
    }
  };

  const requestBlocked = (request: Request): string | null => {
    if (!live) return "Available when this conversation is connected.";
    if (!canEdit) return "This conversation is read-only.";
    if (stopping) return "The turn is stopping.";
    if (request.kind === "question" && !hasCapability(view.capabilities, "questions")) {
      return "This agent does not support answering questions here.";
    }
    return null;
  };

  const respond = async (request: Request, resolution: Resolution) => {
    const latest = store.getSnapshot();
    if (latest.sync !== "synced" || !latest.openRequests.some((entry) => entry.id === request.id)) {
      throw new Error("This request is no longer ready for a response.");
    }
    if (requestBlocked(request) !== null) throw new Error("This request cannot be answered here.");
    await onCurrentConnection(client, (options) =>
      client.call(
        "request/respond",
        { session_id: sessionId, request_id: request.id, resolution },
        options,
      ),
    );
  };

  const status = !online
    ? "Offline · drafts are kept here"
    : view.unreachable !== null
      ? "Session machine is offline"
      : !live
        ? "Waiting for conversation sync"
        : !canEdit
          ? "Read-only access"
          : stopping
            ? "Stopping the agent…"
            : requestCount > 0
              ? "The agent has an open request"
              : steerTarget !== null
                ? "Send to the running turn"
                : running !== null
                  ? "The agent is working · draft a follow-up"
                  : null;

  return (
    <div className="mchat">
      <div className="mchat-history">
        <section
          className="mchat-viewport"
          ref={viewport}
          onScroll={onScroll}
          aria-label="Conversation timeline"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: Focus allows scrolling the timeline by keyboard.
          tabIndex={0}
        >
          <div className="mchat-timeline" ref={content}>
            {view.error !== null ? (
              <p className="mchat-empty mchat-error" role="alert">
                {view.error.message}
              </p>
            ) : view.unreachable !== null ? (
              <p className="mchat-empty" role="status">
                Session machine is offline.
              </p>
            ) : view.session === null ? (
              <p className="mchat-empty" role="status">
                {online ? "Loading conversation…" : "Connect to load the conversation."}
              </p>
            ) : rows[0]?.type === "empty" ? (
              <p className="mchat-empty">No messages yet.</p>
            ) : null}
            {view.hasOlder ? (
              <div className="mchat-page">
                <button
                  type="button"
                  className="mchat-button"
                  disabled={!live || paging}
                  onClick={() => void loadOlder()}
                >
                  {paging ? "Loading earlier messages…" : "Load earlier messages"}
                </button>
                {pageError !== null ? (
                  <p role="alert" className="mchat-error">
                    {pageError}
                  </p>
                ) : null}
              </div>
            ) : null}
            {rows.map((row) => (
              <div key={row.key} data-mchat-row="">
                <TimelineRow row={row} toggleUndone={toggleUndone} />
              </div>
            ))}
            {view.openRequests.map((request) => (
              <RequestCard
                key={request.id}
                request={request}
                item={request.item_id ? getItem(view, request.item_id) : undefined}
                blocked={requestBlocked(request)}
                respond={respond}
              />
            ))}
          </div>
        </section>
        {away ? (
          <button type="button" onClick={follow} className="mchat-button mchat-latest">
            <Icon name="chevronDown" size={18} />
            {requestCount > 0
              ? `${requestCount} open ${requestCount === 1 ? "request" : "requests"}`
              : "Latest messages"}
          </button>
        ) : null}
      </div>
      <div className="mchat-bottom">
        {interruptError !== null ? (
          <p className="mchat-composer-note mchat-error" role="alert">
            {interruptError}
          </p>
        ) : null}
        {running !== null && canOperate ? (
          <div className="mchat-running">
            <span className="mchat-activity-mark" aria-hidden="true" />
            <span>
              {stopping ? "Stopping…" : requestCount > 0 ? "Request open" : "Agent working"}
            </span>
            <button
              type="button"
              className="mchat-button mchat-stop"
              disabled={!canInterrupt || stopping}
              onClick={() => void interrupt()}
            >
              <Icon name="stop" size={15} /> Stop
            </button>
          </div>
        ) : null}
        <Composer
          client={client}
          sessionId={sessionId}
          canEdit={canEdit}
          canSend={canSend}
          steerTarget={steerTarget}
          newestTurn={view.turns.at(-1)?.turn.id ?? null}
          follow={follow}
          status={status}
        />
      </div>
    </div>
  );
}
