// What a `:` command asks of a page of this feature that may not be mounted yet: the command
// leaves its request here and goes to the page; the page takes the request (once) when it is
// mounted, or at once when it already is. Only the Vim keys' commands write here, so with the
// keys off nothing ever does.

import { ValueStore } from "@agentcode/client";
import type { SessionId, UsageGroupBy } from "@agentcode/protocol";
import type { PeriodPreset } from "../usage/period";

interface Request {
  /** Tells one request from the next, so the same request made twice is taken twice. */
  readonly seq: number;
}

/** `:diff [turn]`: the Changes tab of `session`, at turn `index` (null: the whole session). */
export interface ChangesRequest extends Request {
  readonly session: SessionId;
  readonly index: number | null;
}

/** `:usage [period] [by grouping]`. */
export interface UsageRequest extends Request {
  readonly preset?: PeriodPreset;
  readonly groupBy?: UsageGroupBy;
}

/** `:telemetry [part]`: a part of the telemetry page to go to, or a switch to ask about. */
export interface TelemetryRequest extends Request {
  readonly part: "status" | "preview" | "log" | "on" | "off";
}

let seq = 0;

/**
 * One kind of request: `ask` leaves it; the page reads `store` and calls `done` once it has
 * acted on it, so it is acted on once.
 */
export class Requests<T extends Request> {
  readonly store = new ValueStore<T | null>(null);

  ask(request: Omit<T, "seq">): void {
    seq += 1;
    this.store.set({ ...request, seq } as T);
  }

  done(): void {
    this.store.set(null);
  }
}

export const changesRequests = new Requests<ChangesRequest>();
export const usageRequests = new Requests<UsageRequest>();
export const telemetryRequests = new Requests<TelemetryRequest>();

/**
 * Focuses `find()`'s element once the key engine has made it focusable: the engine gives new
 * rows their `tabindex` when it sees the page change, which is just after React draws them.
 */
export function focusSoon(find: () => HTMLElement | null | undefined): void {
  const attempt = (last: boolean) => {
    const el = find();
    if (el == null) return false;
    if (!el.hasAttribute("tabindex") && !last && !isFocusable(el)) return false;
    el.focus({ preventScroll: true });
    if (typeof el.scrollIntoView === "function") el.scrollIntoView({ block: "nearest" });
    return document.activeElement === el;
  };
  queueMicrotask(() => {
    if (!attempt(false)) setTimeout(() => attempt(true), 0);
  });
}

function isFocusable(el: HTMLElement): boolean {
  return (
    el instanceof HTMLButtonElement ||
    el instanceof HTMLInputElement ||
    el instanceof HTMLSelectElement ||
    (el instanceof HTMLAnchorElement && el.hasAttribute("href"))
  );
}
