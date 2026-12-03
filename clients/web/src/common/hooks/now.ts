// The current time for anything that shows a relative time ("5m ago"): one shared clock that
// ticks every 30 seconds while something shows one, so those texts stay true without each
// keeping a timer of its own.

import { useSyncExternalStore } from "react";

/** How often relative times are brought up to date, in ms. */
export const NOW_TICK = 30_000;

const listeners = new Set<() => void>();
let now = Date.now();
let timer: ReturnType<typeof setInterval> | undefined;

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  if (timer === undefined) {
    now = Date.now();
    timer = setInterval(() => {
      now = Date.now();
      for (const l of listeners) l();
    }, NOW_TICK);
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && timer !== undefined) {
      clearInterval(timer);
      timer = undefined;
    }
  };
}

function snapshot(): number {
  return now;
}

/** The current time in ms, updated every `NOW_TICK` while the component is mounted. */
export function useNow(): number {
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}
