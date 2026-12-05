// The session route: subscribes through the session store, shows the header (title, agent,
// status) and mounts the feature areas: the timeline, the request cards and the composer on
// the "Conversation" tab, and any feature tabs beside it. The six usage numbers are a strip
// along the bottom, which the person can hide. The header has the session's own actions
// (rename, archive, and unarchive for an archived one).

import type { SessionView } from "@agentcode/client";
import type { SessionId } from "@agentcode/protocol";
import { useEffect, useMemo } from "react";
import { createPortal } from "react-dom";
import { ErrorBoundary } from "../../common/components/ErrorBoundary";
import { StatusBadge } from "../../common/components/StatusBadge";
import { TabPanel, Tabs } from "../../common/components/Tabs";
import { useApp, useConnectionInfo, useServerView, useSessionView } from "../../common/hooks/app";
import { useBottomLineSlot } from "../../common/hooks/keys";
import { preloadMarkdown } from "../../common/markdown/Markdown";
import { Revealed } from "../../common/text/Revealed";
import { useAgentNames } from "../../common/trust/agents";
import { TrustBanner } from "../../common/trust/TrustBanner";
import type { SessionFeatureProps } from "../../extensions/types";
import { navigate, pathOf } from "../router";
import { SessionActions } from "./SessionActions";
import { useSessionKeys } from "./session-keys";
import { UsageStrip } from "./UsageStrip";

const CONVERSATION = "conversation";

/** Turns the session has had: held turns, or the newest index + 1 when older ones are not held. */
export function turnCount(view: SessionView): number {
  const last = view.turns[view.turns.length - 1];
  if (!view.hasOlder || last === undefined) return view.turns.length;
  return last.turn.index + 1;
}

export function SessionRoute({
  sessionId,
  tab,
}: {
  readonly sessionId: SessionId;
  readonly tab: string | undefined;
}) {
  const view = useSessionView(sessionId);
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
  return <SessionLayout props={props} tab={tab} />;
}

function SessionLayout({ props, tab }: { props: SessionFeatureProps; tab: string | undefined }) {
  const { registry } = useApp();
  const server = useServerView();
  const { session, view } = props;
  // The agent's name as the session's project sees the agents.
  const agentNames = useAgentNames(server.projects.find((p) => p.id === session.project_id));
  const tabs = useMemo(
    () => registry.tabs.filter((t) => t.visible?.(props) ?? true),
    [registry.tabs, props],
  );
  const selected = tab !== undefined && tabs.some((t) => t.id === tab) ? tab : CONVERSATION;
  const idBase = `session-${session.id}`;
  const Timeline = registry.slots.timeline;
  const Requests = registry.slots.requests;
  const Composer = registry.slots.composer;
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

  useEffect(() => {
    const previous = document.title;
    document.title = `${session.title ?? "Session"} · agentcode`;
    return () => {
      document.title = previous;
    };
  }, [session.title]);

  return (
    // Never shorter than what the conversation, a request and the prompt box need together:
    // below that (a phone on its side) the whole view scrolls, the prompt box last.
    <div className="flex h-full min-h-[28rem] flex-col" data-testid="session-view">
      <header className="flex flex-col gap-2 border-b border-line bg-surface px-4 py-3 short:gap-1 short:py-2">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <h1 className="min-w-0 flex-1 truncate text-base font-semibold">
            {session.title ?? "Untitled session"}
          </h1>
          <StatusBadge status={session.status} />
          {registry.headerActions.map((a) => (
            <ErrorBoundary key={a.id} label={`The "${a.id}" action`} fallback={null}>
              <a.component {...props} />
            </ErrorBoundary>
          ))}
          <SessionActions session={session} view={view} />
        </div>
        <p className="text-xs text-muted">
          <span data-testid="session-agent">
            {/* A project's agent is named by its files: drawn with hidden characters marked. */}
            <Revealed exact breaks text={agentNames.get(session.agent_id) ?? session.agent_id} />
          </span>
          {session.config.model !== undefined && session.config.model !== null
            ? ` · ${session.config.model}`
            : ""}
          {session.workspace.mode === "worktree" ? ` · worktree ${session.workspace.branch}` : ""}
        </p>
      </header>
      <TrustBanner projectId={session.project_id} />
      {tabs.length > 0 ? (
        <Tabs
          className="border-b border-line bg-surface px-2"
          label="Session views"
          idBase={idBase}
          selected={selected}
          tabs={[{ id: CONVERSATION, label: "Conversation" }, ...tabs]}
          onSelect={(id) =>
            navigate(id === CONVERSATION ? pathOf("s", session.id) : pathOf("s", session.id, id), {
              replace: true,
            })
          }
        />
      ) : null}
      {selected === CONVERSATION ? (
        <TabPanel idBase={idBase} id={CONVERSATION} className="flex min-h-0 flex-1 flex-col">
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
          {Composer !== undefined ? (
            <div data-slot="composer" className="shrink-0 border-t border-line bg-surface">
              <ErrorBoundary label="The composer">
                <Composer {...props} />
              </ErrorBoundary>
            </div>
          ) : null}
        </TabPanel>
      ) : (
        <TabPanel idBase={idBase} id={selected} className="min-h-0 flex-1 overflow-y-auto">
          {tabs
            .filter((t) => t.id === selected)
            .map((t) => (
              <ErrorBoundary key={t.id} label={`The "${t.label}" tab`}>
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
