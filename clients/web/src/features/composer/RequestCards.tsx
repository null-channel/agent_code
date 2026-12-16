// The request cards above the composer: one per open request, and in place, a short line
// for a request another client answered (or that expired) while it was shown here. When a
// blocking request opens in the session being viewed, the focus moves to its card, except from a
// text field or an open dialog or drawer: someone typing keeps the caret (a key meant for
// the prompt must not land on the card), and the request is announced instead.

import { getItem } from "@agentcode/client";
import type { Request, RequestId, Resolution } from "@agentcode/protocol";
import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { hasScope, isTextField, wouldLeaveTrap } from "../../common";
import { useKeysEnabled } from "../../common/hooks/keys";
import { isAsyncQuestion } from "../../common/requests";
import type { SessionFeatureProps } from "../../extensions/types";
import { leaveTo } from "./card-keys";
import { RequestCard, requestLabel } from "./RequestCard";
import type { CardActions } from "./request-keys";
import {
  cursorBeforeCard,
  focusPrompt,
  markAnswered,
  markClosed,
  markSeenOpen,
  onCardFocusRequest,
  setCardsInView,
  takeCardFocus,
  unmarkAnswered,
  visibleRequests,
} from "./request-state";
import { useRequestKeys } from "./useRequestKeys";

export function RequestCards({ view, session, call, scopes }: SessionFeatureProps) {
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const canAnswer = hasScope(scopes, "operate");
  const cards = useRef(new Map<RequestId, HTMLElement>());
  const shownOpen = useRef<Set<RequestId> | null>(null);

  // The Vim keys (docs/keyboard.md 3.4, section 4): a request never takes the cursor; the
  // request keys answer it, `r` goes into its card.
  const vim = useKeysEnabled();
  const actions = useRef(new Map<RequestId, CardActions>());
  useRequestKeys({ sessionId: session.id, open: view.openRequests, canAnswer, actions });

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

  // What the live region says: a request that opened without taking the focus.
  const [announcement, setAnnouncement] = useState("");

  // Only blocking requests can take focus. Announce the others while work continues.
  const openIds = view.openRequests.map((r) => r.id);
  const openKey = openIds.join(" ");
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the open set changes.
  useEffect(() => {
    const before = shownOpen.current;
    const fresh = view.openRequests.filter((r) => before === null || !before.has(r.id));
    const blocking = fresh.filter((r) => !isAsyncQuestion(r));
    shownOpen.current = new Set(openIds);
    if (takeCardFocus(session.id)) focusFirstOpen(openIds);
    else if (fresh.length === 0) return;
    // An open dialog or drawer holds the focus as a text field does: the person is busy in
    // it, and the card is behind it. With the Vim keys on the focus is the cursor, which a
    // request never takes.
    else if (
      blocking.length > 0 &&
      !vim &&
      !isTextField(document.activeElement) &&
      !wouldLeaveTrap(region.current)
    ) {
      focusFirstOpen(blocking.map((r) => r.id));
    } else {
      const first = fresh[0];
      const what =
        fresh.length === 1 && first !== undefined
          ? `${requestLabel(first)} waiting for your answer, above the prompt.`
          : `${fresh.length} requests waiting for your answer, above the prompt.`;
      // The text changes each time (a trailing no-break space or not), so the same words
      // are announced again.
      setAnnouncement((before) => (before === what ? `${what} ` : what));
    }
  }, [openKey, session.id, focusFirstOpen]);

  // The waiting indicator asks for the focus while this is mounted.
  useEffect(
    () =>
      onCardFocusRequest(() => {
        if (takeCardFocus(session.id)) focusFirstOpen(view.openRequests.map((r) => r.id));
      }),
    [session.id, view.openRequests, focusFirstOpen],
  );

  // The card holding the focus, so that the focus goes to the prompt when that card closes
  // (answered, dismissed or closed) instead of falling to the page body.
  const focusedCard = useRef<RequestId | null>(null);
  const visibleKey = visible.map((r) => r.id).join(" ");
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the visible set changes.
  useEffect(() => {
    const held = focusedCard.current;
    if (held === null || visible.some((r) => r.id === held)) return;
    focusedCard.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body) return;
    // With the Vim keys, back to where the cursor was before it went into the card.
    const back = vim ? cursorBeforeCard() : null;
    if (back !== null) leaveTo(back);
    else focusPrompt(session.id);
  }, [visibleKey, session.id]);

  // Whether the open cards are on screen, for the waiting indicator. Without an
  // IntersectionObserver, cards that are mounted count as seen.
  const region = useRef<HTMLElement | null>(null);
  const hasOpen = view.openRequests.length > 0;
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-observes when the cards mount or go.
  useEffect(() => {
    const el = region.current;
    if (!hasOpen || el === null) {
      setCardsInView(session.id, false);
      return;
    }
    if (typeof IntersectionObserver === "undefined") {
      setCardsInView(session.id, true);
      return () => setCardsInView(session.id, false);
    }
    const observer = new IntersectionObserver((entries) => {
      const entry = entries[entries.length - 1];
      if (entry !== undefined) setCardsInView(session.id, entry.isIntersecting);
    });
    observer.observe(el);
    return () => {
      observer.disconnect();
      setCardsInView(session.id, false);
    };
  }, [hasOpen, session.id, visible.length > 0]);

  // Always in the page, so assistive technology hears it change.
  const live = (
    <p className="sr-only" role="status" data-testid="request-announcement">
      {announcement}
    </p>
  );
  if (visible.length === 0) return live;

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
    <>
      {live}
      <section
        // Never taller than about half the window, so the conversation above and the prompt
        // below stay in view; a long request scrolls here.
        className="mx-auto flex max-h-[50dvh] w-full max-w-3xl flex-col gap-2 overflow-y-auto px-4 py-2"
        aria-label="Open requests"
        data-testid="request-cards"
        ref={region}
        onFocus={(e) => {
          const card = e.target.closest<HTMLElement>("[data-request-id]");
          const id = card?.dataset.requestId;
          focusedCard.current = visible.find((r) => r.id === id)?.id ?? null;
        }}
        onBlur={(e) => {
          // A focused element that is removed may report a blur with nowhere to go: keep the
          // card then, so the effect above can hand the focus on.
          const next = e.relatedTarget;
          if (next instanceof Node && !e.currentTarget.contains(next)) focusedCard.current = null;
        }}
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
            register={(a) => {
              if (a === null) actions.current.delete(r.id);
              else actions.current.set(r.id, a);
            }}
            onLeave={() => leaveTo(cursorBeforeCard())}
          />
        ))}
      </section>
    </>
  );
}
