// The session store: the session reducer behind a subscribable, immutable view.

import type {
  AnyEvent,
  MachineId,
  SessionId,
  SessionItemsParams,
  SessionItemsResult,
  SessionSubscribeResult,
} from "@agentcode/protocol";
import {
  type Applied,
  applyError,
  applyEvent,
  applyPage,
  applyReply,
  applySubscribeResult,
  applyUnreachable,
  type Step,
  skipEvent,
} from "./session-reducer.js";
import { emptyView, oldestItem, type SessionView } from "./session-view.js";
import { type ReadableStore, ValueStore } from "./store.js";

/**
 * One session's view, kept up to date by applying a subscribe result, then events, deltas
 * and pages. The client feeds it; tests and tools can feed it directly.
 *
 * `getSnapshot()` returns an immutable `SessionView` whose identity changes only when its
 * content does, so `useSyncExternalStore(store.subscribe, store.getSnapshot)` renders only
 * on real changes.
 */
export class SessionStore implements ReadableStore<SessionView> {
  private readonly value: ValueStore<SessionView>;

  constructor(readonly sessionId: SessionId) {
    this.value = new ValueStore(emptyView(sessionId));
  }

  readonly getSnapshot = (): SessionView => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  private commit(s: Step): Applied {
    this.value.set(s.view);
    return s.applied;
  }

  /** Applies a `session/subscribe` result. */
  applySubscribeResult(result: SessionSubscribeResult): Applied {
    return this.commit(applySubscribeResult(this.getSnapshot(), result));
  }

  /** Applies one event (events of other sessions are ignored). */
  applyEvent(event: AnyEvent): Applied {
    return this.commit(applyEvent(this.getSnapshot(), event));
  }

  /**
   * Applies several events and notifies once. Stops at the first that needs a resubscribe
   * and returns `needs_resync`; otherwise returns `changed` when any changed the view.
   */
  applyEvents(events: readonly AnyEvent[]): Applied {
    const before = this.getSnapshot();
    let view = before;
    for (const event of events) {
      const s = applyEvent(view, event);
      view = s.view;
      if (s.applied === "needs_resync") {
        this.value.set(view);
        return "needs_resync";
      }
    }
    this.value.set(view);
    return view === before ? "unchanged" : "changed";
  }

  /** Advances the cursor past an event that could not be read. */
  skipEvent(seq: number | undefined): Applied {
    return this.commit(skipEvent(this.getSnapshot(), seq));
  }

  /** Applies a `session/items` page. */
  applyPage(page: SessionItemsResult): Applied {
    return this.commit(applyPage(this.getSnapshot(), page));
  }

  /** Applies a call's reply when it carries state (see `applyReply`). */
  applyReply(method: string, result: unknown): Applied {
    return this.commit(applyReply(this.getSnapshot(), method, result));
  }

  /** Records that subscribing failed for good. */
  setError(code: number, message: string): void {
    this.commit(applyError(this.getSnapshot(), code, message));
  }

  /**
   * Records that the session's machine is not connected (the machine's id, or null when
   * the error named none), or, with undefined, that it can be reached again.
   */
  setUnreachable(machineId: MachineId | null | undefined): void {
    this.commit(applyUnreachable(this.getSnapshot(), machineId));
  }

  /**
   * Params for `session/items` to page further back, or undefined when nothing older
   * exists. Pages by the oldest held item, or by the oldest turn when no item is held.
   */
  olderPageParams(limit?: number): SessionItemsParams | undefined {
    const view = this.getSnapshot();
    if (!view.hasOlder) return undefined;
    const params: SessionItemsParams = { session_id: this.sessionId };
    if (limit !== undefined) params.limit = limit;
    const oldest = oldestItem(view);
    if (oldest !== undefined) {
      params.before_item = oldest.id;
      return params;
    }
    const first = view.turns[0];
    if (first === undefined) return undefined;
    params.before_turn = first.turn.id;
    return params;
  }
}
