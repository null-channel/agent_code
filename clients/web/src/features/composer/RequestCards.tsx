// The request cards above the composer: one per open request, and in place, a short line
// for a request another client answered (or that expired) while it was shown here. When a
// request opens in the session being viewed, the focus moves to its card.

import { getItem } from "@agentcode/client";
import type { Request, RequestId, Resolution } from "@agentcode/protocol";
import { useCallback, useEffect, useReducer, useRef } from "react";
import { hasScope } from "../../common";
import type { SessionFeatureProps } from "../../extensions/types";
import { RequestCard } from "./RequestCard";
import {
  markAnswered,
  markClosed,
  markSeenOpen,
  onCardFocusRequest,
  takeCardFocus,
  unmarkAnswered,
  visibleRequests,
} from "./request-state";

export function RequestCards({ view, session, call, scopes }: SessionFeatureProps) {
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const canAnswer = hasScope(scopes, "operate");
  const cards = useRef(new Map<RequestId, HTMLElement>());
  const shownOpen = useRef<Set<RequestId> | null>(null);

  for (const r of view.openRequests) markSeenOpen(r.id);
  const latestTurnId = view.turns[view.turns.length - 1]?.turn.id ?? null;
  const visible = visibleRequests(view.requests, view.runningTurn?.id ?? null, latestTurnId);

  const focusFirstOpen = useCallback((ids: readonly RequestId[]) => {
    for (const id of ids) {
      const el = cards.current.get(id);
      if (el !== undefined) {
        el.focus();
        el.scrollIntoView?.({ block: "nearest" });
        return;
      }
    }
  }, []);

  // A request that opened since the last render takes the focus.
  const openIds = view.openRequests.map((r) => r.id);
  const openKey = openIds.join(" ");
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the open set changes.
  useEffect(() => {
    const before = shownOpen.current;
    const fresh = openIds.filter((id) => before === null || !before.has(id));
    shownOpen.current = new Set(openIds);
    if (takeCardFocus(session.id)) focusFirstOpen(openIds);
    else if (fresh.length > 0) focusFirstOpen(fresh);
  }, [openKey, session.id, focusFirstOpen]);

  // The waiting indicator asks for the focus while this is mounted.
  useEffect(
    () =>
      onCardFocusRequest(() => {
        if (takeCardFocus(session.id)) focusFirstOpen(view.openRequests.map((r) => r.id));
      }),
    [session.id, view.openRequests, focusFirstOpen],
  );

  if (visible.length === 0) return null;

  const respond = async (request: Request, resolution: Resolution) => {
    markAnswered(request.id);
    try {
      await call("request/respond", {
        session_id: session.id,
        request_id: request.id,
        resolution,
      });
    } catch (error) {
      unmarkAnswered(request.id);
      rerender();
      throw error;
    }
  };

  return (
    <section
      className="mx-auto flex max-w-3xl flex-col gap-2 px-4 py-2"
      aria-label="Open requests"
      data-testid="request-cards"
    >
      {visible.map((r) => (
        <RequestCard
          key={r.id}
          ref={(el) => {
            if (el === null) cards.current.delete(r.id);
            else cards.current.set(r.id, el);
          }}
          request={r}
          item={r.item_id !== undefined ? getItem(view, r.item_id) : undefined}
          canAnswer={canAnswer}
          respond={(resolution) => respond(r, resolution)}
          onClose={() => {
            markClosed(r.id);
            rerender();
          }}
        />
      ))}
    </section>
  );
}
