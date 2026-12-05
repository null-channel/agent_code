// Binds the request keys of request-keys.ts for the request cards of one session. The
// request under the cursor is answered, else the one that has waited longest in this
// session. A key that the guard holds back is declined: it does what it would have done had
// the request not been there (usually nothing), and the bottom line says why.

import type { Request, RequestId, SessionId } from "@agentcode/protocol";
import { type RefObject, useEffect, useRef } from "react";
import { type KeyContext, useKeys, useKeysEnabled } from "../../common/hooks/keys";
import {
  ANSWER_KINDS,
  type AnswerKey,
  byAge,
  type CardActions,
  offeredKinds,
  REQUEST_KEYS,
  requestUnderCursor,
  ShownClock,
} from "./request-keys";
import { areCardsInView, onCardsInView, rememberCursor } from "./request-state";

export interface RequestKeysOptions {
  readonly sessionId: SessionId;
  readonly open: readonly Request[];
  readonly canAnswer: boolean;
  readonly actions: RefObject<Map<RequestId, CardActions>>;
}

/** Whether the window has the focus (a page that cannot tell counts as having it). */
function windowFocused(): boolean {
  return typeof document.hasFocus !== "function" || document.hasFocus();
}

export function useRequestKeys(o: RequestKeysOptions): void {
  const enabled = useKeysEnabled();
  const clock = useRef(new ShownClock());
  const { sessionId } = o;
  const ids = o.open.map((r) => r.id);
  const idsKey = ids.join(" ");

  // The guard's clock runs while the cards are on screen.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the open set changes.
  useEffect(() => {
    if (areCardsInView(sessionId)) clock.current.seen(ids, Date.now());
  }, [idsKey, sessionId]);
  useEffect(
    () =>
      onCardsInView(() => {
        if (!areCardsInView(sessionId)) clock.current.clear();
        else clock.current.seen(latestIds.current, Date.now());
      }),
    [sessionId],
  );
  const latestIds = useRef(ids);
  latestIds.current = ids;

  /** The request a key acts on: under the cursor, else the oldest open one. */
  const target = (ctx: KeyContext): Request | null => {
    const under = requestUnderCursor(ctx.target, ctx.row);
    const open = byAge(o.open);
    return open.find((r) => r.id === under) ?? open[0] ?? null;
  };

  const offers = (kind: string) => () =>
    o.canAnswer && o.open.some((r) => offeredKinds(r).includes(kind));
  const anyOpen = () => o.open.some((r) => r.status === "open");

  /** Whether the guard lets an answer through; says why not when it does not. */
  const guarded = (request: Request, ctx: KeyContext): boolean => {
    if (!windowFocused()) return true;
    if (clock.current.settled(request.id, Date.now())) return false;
    ctx.say("Not answered: the request has only just appeared");
    return true;
  };

  const answer = (key: AnswerKey) => ({
    when: offers(ANSWER_KINDS[key]),
    run: (ctx: KeyContext) => {
      const request = target(ctx);
      if (request === null || guarded(request, ctx)) return false;
      const card = o.actions.current.get(request.id);
      if (card === undefined || !card.choose(ANSWER_KINDS[key])) {
        ctx.say("This request has no such answer");
      }
      return true;
    },
  });

  const enter = (
    ctx: { target: HTMLElement | null; say: KeyContext["say"] },
    request: Request | null,
  ) => {
    const card = request === null ? undefined : o.actions.current.get(request.id);
    if (card === undefined) {
      ctx.say("No open request");
      return;
    }
    rememberCursor(ctx.target);
    card.enter();
  };

  useKeys(
    REQUEST_KEYS,
    {
      keys: {
        a: answer("a"),
        s: answer("s"),
        A: answer("A"),
        d: answer("d"),
        D: answer("D"),
        x: {
          when: () => o.canAnswer && anyOpen(),
          run: (ctx) => {
            const request = target(ctx);
            if (request === null || guarded(request, ctx)) return false;
            o.actions.current.get(request.id)?.dismiss();
            return true;
          },
        },
        r: { when: anyOpen, run: (ctx) => enter(ctx, target(ctx)) },
      },
      commands: {
        respond: (ctx) => enter(ctx, byAge(o.open)[0] ?? null),
      },
    },
    { enabled },
  );
}
