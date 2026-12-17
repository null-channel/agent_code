import type { ReadableStore, SessionView } from "@agentcode/client";

// Deltas can arrive much faster than the display refreshes. Keep the client's
// snapshot current for event handlers, but wake React only once per frame for
// a burst of item edits. Durable events (including requests and turn changes)
// advance lastSeq and flush immediately, even in a background tab.
export function sessionFrames(store: ReadableStore<SessionView>): ReadableStore<SessionView> {
  if (typeof requestAnimationFrame !== "function") return store;
  return {
    getSnapshot: store.getSnapshot,
    subscribe(notify) {
      let previous = store.getSnapshot();
      let frame: number | null = null;
      const cancel = () => {
        if (frame !== null) cancelAnimationFrame(frame);
        frame = null;
      };
      const unsubscribe = store.subscribe(() => {
        const next = store.getSnapshot();
        const streaming =
          next.turns !== previous.turns &&
          next.lastSeq === previous.lastSeq &&
          next.runningTurn !== null &&
          next.runningTurn === previous.runningTurn &&
          next.session === previous.session &&
          next.requests === previous.requests &&
          next.sync === previous.sync &&
          next.hasOlder === previous.hasOlder;
        previous = next;
        if (!streaming) {
          cancel();
          notify();
        } else if (frame === null) {
          frame = requestAnimationFrame(() => {
            frame = null;
            notify();
          });
        }
      });
      return () => {
        cancel();
        unsubscribe();
      };
    },
  };
}
