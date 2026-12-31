// The session route: subscribes through the session store, shows the header (title, agent,
// status) and mounts the feature areas: the timeline, the request cards and the composer on
// the "Conversation" tab, and any feature tabs beside it. The six usage numbers are a strip
// along the bottom, which the person can hide. The header has the session's own actions
// (rename, archive, and unarchive for an archived one). Once the server has other computers
// the line under the tabs ends with the session's computer ("on laptop"). A session on
// another computer that is not connected says so in one line (`Unreachable`), in place of
// "Loading session…" or above the conversation it last showed, until the session is back.

import { machineById, type SessionView, sessionMachine } from "@agentcode/client";
import { ERROR_CODES, type SessionId, type SessionStatus } from "@agentcode/protocol";
import { useEffect, useMemo, useRef } from "react";
import { createPortal } from "react-dom";
import { Button } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { PanelDivider } from "../../common/components/PanelDivider";
import { StatusBadge } from "../../common/components/StatusBadge";
import { TabPanel, Tabs } from "../../common/components/Tabs";
import { peekFirstPrompt } from "../../common/first-prompt";
import {
  useApp,
  useConnectionInfo,
  useServerView,
  useSessionView,
  useStore,
} from "../../common/hooks/app";
import { paneAttrs, useBottomLineSlot, useKeys } from "../../common/hooks/keys";
import { useMediaQuery } from "../../common/hooks/media";
import { preloadMarkdown } from "../../common/markdown/Markdown";
import { PromptPreview } from "../../common/prompt/PromptPreview";
import { QUESTIONS } from "../../common/questions";
import { isAsyncQuestion } from "../../common/requests";
import { useComputerName } from "../../common/run-on/run-on";
import { Revealed } from "../../common/text/Revealed";
import { useAgentNames } from "../../common/trust/agents";
import { TrustBanner } from "../../common/trust/TrustBanner";
import { useWorkflowActivity, WorkflowIndicator } from "../../common/WorkflowActivity";
import type { SessionFeatureProps } from "../../extensions/types";
import { navigate, pathOf } from "../router";
import { SessionActions } from "./SessionActions";
import { useConversationReview } from "./SessionDot";
import { SESSION_KEYS, useSessionKeys } from "./session-keys";
import { UsageStrip } from "./UsageStrip";

const CONVERSATION = "conversation";

function SessionHeaderStatus({
  sessionId,
  status,
  unread,
}: {
  sessionId: SessionId;
  status: SessionStatus;
  unread: boolean;
}) {
  const workflow = useWorkflowActivity(sessionId);
  if (workflow && status === "idle" && !unread) return null;
  return <StatusBadge status={status} unread={unread} />;
}

function SessionWorkflow({ sessionId, link }: { sessionId: SessionId; link: boolean }) {
  const workflow = useWorkflowActivity(sessionId);
  // Reserve the icon's width so starting a workflow can't add a scrollbar to the tabs.
  return (
    <span
      aria-live="polite"
      aria-atomic="true"
      className="@container/workflow flex min-w-8 flex-1 items-center"
    >
      {workflow && (
        <WorkflowIndicator
          activity={workflow}
          title={workflow.label}
          to={link ? pathOf("s", sessionId, "workflows") : undefined}
        />
      )}
    </span>
  );
}

/** Turns the session has had: held turns, or the newest index + 1 when older ones are not held. */
export function turnCount(view: SessionView): number {
  const last = view.turns[view.turns.length - 1];
  if (!view.hasOlder || last === undefined) return view.turns.length;
  return last.turn.index + 1;
}

/** One line saying the session's computer is not connected, naming it when it is known. */
function Unreachable({ view, className }: { view: SessionView; className?: string }) {
  const server = useServerView();
  if (view.unreachable === null) return null;
  const id = view.unreachable.machineId;
  const machine = id === null ? undefined : machineById(server, id);
  return (
    <p
      className={cx("text-sm text-muted", className)}
      role="status"
      data-testid="session-unreachable"
    >
      {machine !== undefined
        ? `${machine.name} is not connected.`
        : "This session's computer is not connected."}
    </p>
  );
}

export function SessionRoute({
  sessionId,
  tab,
  titleSlot,
}: {
  readonly titleSlot: HTMLDivElement | null;
  readonly sessionId: SessionId;
  readonly tab: string | undefined;
}) {
  const { servers, serverSessions } = useApp();
  const server = servers.current();
  const view = useSessionView(sessionId);
  const opened = view.session?.id;
  const errorCode = view.error?.code;
  useEffect(() => {
    if (!server || server !== servers.current()) return;
    if (errorCode === ERROR_CODES.not_found) serverSessions.missing(server, sessionId);
    else if (opened === sessionId) serverSessions.opened(server, sessionId);
  }, [serverSessions, servers, server, sessionId, opened, errorCode]);
  const info = useConnectionInfo();

  useEffect(() => {
    preloadMarkdown();
  }, []);

  if (view.error !== null) {
    return (
      <div className="p-6" role="alert">
        <h1 className="text-lg font-semibold">This session cannot be opened</h1>
        <p className="mt-1 text-sm text-muted">{view.error.message}</p>
      </div>
    );
  }
  if (view.session === null || view.capabilities === null || info === null) {
    if (view.unreachable !== null) return <Unreachable view={view} className="p-6" />;
    const first = peekFirstPrompt(sessionId);
    if (first)
      return (
        <div className="mx-auto max-w-3xl px-4 py-3">
          <PromptPreview draft={first} label="Opening session…" />
        </div>
      );
    return (
      <div className="p-6 text-sm text-muted" role="status">
        Loading session…
      </div>
    );
  }
  const props: SessionFeatureProps = {
    view,
    session: view.session,
    capabilities: view.capabilities,
    call: info.call,
    client: info.client,
    scopes: info.scopes,
    serverCapabilities: info.server.capabilities,
  };
  return <SessionLayout props={props} tab={tab} titleSlot={titleSlot} />;
}

function SessionLayout({
  props,
  tab,
  titleSlot,
}: {
  props: SessionFeatureProps;
  tab: string | undefined;
  titleSlot: HTMLDivElement | null;
}) {
  const { registry, layout } = useApp();
  const server = useServerView();
  const { session, view } = props;
  // The agent's name as the session's project sees the agents.
  const agentNames = useAgentNames(server.projects.find((p) => p.id === session.project_id));
  // Where the session is, said once the server has other computers (this one by its name).
  const computerName = useComputerName();
  const machineId = sessionMachine(server, session);
  const computer =
    server.machines.length === 0 || machineId === undefined ? null : computerName(machineId);
  const tabs = useMemo(
    () => registry.tabs.filter((t) => t.visible?.(props) ?? true),
    [registry.tabs, props],
  );
  const selected = tab !== undefined && tabs.some((t) => t.id === tab) ? tab : CONVERSATION;
  const unread = useConversationReview(session, view, selected === CONVERSATION);
  const idBase = `session-${session.id}`;
  const Timeline = registry.slots.timeline;
  const Requests = registry.slots.requests;
  const Composer = registry.slots.composer;
  const questions = session.project_id === QUESTIONS;
  const Changes = questions ? undefined : registry.slots.changes;
  const wide = useMediaQuery("(min-width: 80rem)");
  const showChanges = useStore(layout).changesVisible ?? wide;
  const changesPane = useRef<HTMLElement>(null);
  const changesButton = useRef<HTMLButtonElement>(null);
  const toggleChanges = () => {
    const focused = document.activeElement;
    if (
      changesPane.current?.contains(focused) ||
      focused?.getAttribute("aria-controls") === `${idBase}-turn-changes`
    )
      changesButton.current?.focus();
    layout.setChangesVisible(!showChanges);
  };
  useKeys(
    SESSION_KEYS,
    { keys: { gc: toggleChanges } },
    {
      enabled: selected === CONVERSATION && Changes !== undefined,
    },
  );
  const keysDialog = useSessionKeys({
    session,
    view,
    call: props.call,
    tabs: [CONVERSATION, ...tabs.map((t) => t.id)],
    selected,
    conversation: CONVERSATION,
  });
  // With the Vim keys on, the usage strip sits in the bottom line's slot, after a few words
  // while a request waits here; with them off, along the bottom of the session as before.
  const slot = useBottomLineSlot();
  const strip = <UsageStrip usage={view.usage} turns={turnCount(view)} inline={slot !== null} />;
  const waiting = view.openRequests.length;
  // The session feed marks any open request as waiting so the sidebar
  // can flag it. Here we also know whether the agent is still working.
  const workingWithQuestions =
    session.status === "waiting" &&
    view.runningTurn !== null &&
    waiting > 0 &&
    view.openRequests.every(isAsyncQuestion);

  useEffect(() => {
    const previous = document.title;
    document.title = `${session.title ?? "Session"} · agentcode`;
    return () => {
      document.title = previous;
    };
  }, [session.title]);

  // The keyboard follows DOM order: left of the timeline when split, below it when stacked.
  const turnChanges =
    Changes !== undefined && showChanges ? (
      <aside
        key="turn-changes"
        id={`${idBase}-turn-changes`}
        ref={changesPane}
        aria-label="Turn changes"
        {...paneAttrs("conversation-changes")}
        tabIndex={-1}
        className="h-(--panel-changesHeight) max-h-[var(--panel-changesHeight,32%)] xl:h-auto min-h-0 min-w-0 overflow-auto border-t border-line xl:max-h-none xl:w-(--changes-width) xl:border-t-0 xl:border-r"
      >
        <ErrorBoundary label="The turn changes">
          <Changes key={session.project_id} {...props} />
        </ErrorBoundary>
      </aside>
    ) : null;

  const changesDivider = turnChanges && (
    <PanelDivider
      key={wide ? "changes-width" : "changes-height"}
      panel={wide ? "changesWidth" : "changesHeight"}
      label="Resize turn changes"
      controls={`${idBase}-turn-changes`}
      edge={wide ? "right" : "top"}
      minPx={wide ? 180 : 52}
      maxPercent={wide ? 62 : 42}
      scope="[data-session-layout]"
    />
  );

  return (
    // Never shorter than what the conversation, a request and the prompt box need together:
    // below that (a phone on its side) the whole view scrolls, the prompt box last.
    <div
      className={cx(
        "flex h-full min-h-[28rem] flex-col [--changes-width:0%]",
        selected === CONVERSATION &&
          turnChanges !== null &&
          "xl:[--changes-width:var(--panel-changesWidth,46%)]",
      )}
      data-session-layout=""
      data-testid="session-view"
    >
      {titleSlot !== null &&
        createPortal(
          <>
            <h1
              title={session.title ?? "Untitled session"}
              className="min-w-0 flex-1 truncate px-1 text-sm font-semibold"
            >
              {session.title ?? (questions ? "New question" : "Untitled session")}
            </h1>
            {registry.headerActions.map((a) => (
              <ErrorBoundary key={a.id} label={`The "${a.id}" action`} fallback={null}>
                <a.component {...props} />
              </ErrorBoundary>
            ))}
            <SessionActions session={session} view={view} />
          </>,
          titleSlot,
        )}
      <div className="@container shrink-0 border-b border-line bg-surface">
        {/* The three equal tracks after the changes pane belong to the conversation.
            Its middle track centers the model over the messages as either sidebar toggles. */}
        <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center @min-[42rem]:grid-cols-[var(--changes-width)_repeat(3,minmax(0,1fr))]">
          <div className="@container/views col-span-2 row-start-1 flex min-w-0 items-center">
            {tabs.length > 0 ? (
              <Tabs
                className="min-w-0 px-2 @max-[26rem]/views:[&>button]:px-1.5"
                label="Session views"
                idBase={idBase}
                selected={selected}
                tabs={[{ id: CONVERSATION, label: "Conversation" }, ...tabs]}
                onSelect={(id) =>
                  navigate(
                    id === CONVERSATION ? pathOf("s", session.id) : pathOf("s", session.id, id),
                    {
                      replace: true,
                    },
                  )
                }
              />
            ) : null}
            <SessionWorkflow
              sessionId={session.id}
              link={selected !== "workflows" && tabs.some((t) => t.id === "workflows")}
            />
          </div>
          <p className="col-start-1 min-w-0 truncate px-3 py-1 text-xs text-muted @min-[42rem]:col-start-3 @min-[42rem]:row-start-1 @min-[42rem]:text-center">
            <span data-testid="session-agent">
              {/* A project's agent is named by its files: drawn with hidden characters marked. */}
              <Revealed exact breaks text={agentNames.get(session.agent_id) ?? session.agent_id} />
            </span>
            {session.config.model !== undefined && session.config.model !== null
              ? ` · ${session.config.model}`
              : ""}
            {session.workspace.mode === "worktree" ? ` · worktree ${session.workspace.branch}` : ""}
            {computer !== null ? (
              <span data-testid="session-computer">{` · on ${computer}`}</span>
            ) : null}
          </p>
          <div className="col-start-2 flex flex-wrap items-center justify-end gap-x-2 px-2 py-1 @min-[42rem]:col-start-4 @min-[42rem]:row-start-1">
            {selected === CONVERSATION && Changes !== undefined ? (
              <Button
                ref={changesButton}
                size="sm"
                variant="ghost"
                icon="edit"
                aria-expanded={showChanges}
                aria-controls={showChanges ? `${idBase}-turn-changes` : undefined}
                onClick={toggleChanges}
              >
                {showChanges ? "Hide changes" : "Show changes"}
              </Button>
            ) : null}
            <SessionHeaderStatus
              sessionId={session.id}
              status={workingWithQuestions ? "running" : session.status}
              unread={unread}
            />
          </div>
        </div>
      </div>
      <Unreachable view={view} className="border-b border-line bg-surface px-3 py-1.5" />
      {questions ? (
        <p className="border-b border-line px-3 py-1.5 text-center text-xs text-muted">
          Questions · Text only · No file access or commands
        </p>
      ) : (
        <TrustBanner projectId={session.project_id} />
      )}
      {selected === CONVERSATION ? (
        <TabPanel
          idBase={idBase}
          id={CONVERSATION}
          className="flex min-h-0 flex-1 flex-col xl:flex-row"
        >
          {wide ? turnChanges : null}
          {wide ? changesDivider : null}
          <div key="conversation" className="flex min-h-0 min-w-0 flex-1 flex-col">
            {/* Keeps a usable height whatever is below it: the request cards give way first. */}
            <div
              className="min-h-[clamp(4rem,22dvh,10rem)] flex-1 overflow-y-auto"
              data-slot="timeline"
            >
              {Timeline !== undefined ? (
                <ErrorBoundary label="The timeline">
                  <Timeline {...props} />
                </ErrorBoundary>
              ) : null}
            </div>
            {Requests !== undefined ? (
              // Shrinks (its content scrolls) before the composer gives way: a tall request
              // card must never push the prompt box off the screen.
              <div data-slot="requests" className="flex min-h-0 flex-col">
                <ErrorBoundary label="The request cards">
                  <Requests {...props} />
                </ErrorBoundary>
              </div>
            ) : null}
            {Composer !== undefined && props.scopes.includes("operate") ? (
              <PanelDivider
                panel="composer"
                controls={`${idBase}-composer`}
                label="Resize prompt panel"
                edge="top"
                minPx={88}
                maxPercent={48}
              />
            ) : null}
            {Composer !== undefined ? (
              <div
                id={`${idBase}-composer`}
                data-slot="composer"
                className="grid min-h-(--panel-composer) shrink-0 border-t border-line bg-surface"
              >
                <ErrorBoundary label="The composer">
                  <Composer {...props} />
                </ErrorBoundary>
              </div>
            ) : null}
          </div>
          {wide ? null : changesDivider}
          {wide ? null : turnChanges}
        </TabPanel>
      ) : (
        <TabPanel idBase={idBase} id={selected} className="min-h-0 flex-1 overflow-y-auto">
          {tabs
            .filter((t) => t.id === selected)
            .map((t) => (
              <ErrorBoundary key={`${session.project_id}:${t.id}`} label={`The "${t.label}" tab`}>
                <t.component {...props} />
              </ErrorBoundary>
            ))}
        </TabPanel>
      )}
      {slot === null
        ? strip
        : createPortal(
            <span className="flex min-w-0 items-center gap-3">
              {waiting > 0 ? (
                <span className="shrink-0 font-medium text-warn" data-testid="slot-waiting">
                  {waiting === 1 ? "A request is waiting" : `${waiting} requests are waiting`}
                </span>
              ) : null}
              {strip}
            </span>,
            slot,
          )}
      {keysDialog}
    </div>
  );
}
