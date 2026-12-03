// Scrolling around the shared virtualised list. `VirtualList` follows the end, says when it
// is there, jumps there on request, keeps the person's place when rows are added above and
// shows a plain list without a viewport; what is left here is telling a list that has just
// mounted (at scroll position 0 before it follows the end) from a person at the top.

import { AT_END_SLACK } from "../../common";

/** The list's scroll element inside `wrapper`. */
export function scrollerOf(wrapper: HTMLElement | null): HTMLElement | null {
  const el = wrapper?.firstElementChild;
  return el instanceof HTMLElement ? el : null;
}

/**
 * False only for a list that has not scrolled yet and holds more than fits: it is at scroll
 * position 0 because it has just mounted, before it follows the end, not because the person
 * went to the top.
 */
export function topInView(el: HTMLElement, scrolled: boolean): boolean {
  return scrolled || el.scrollHeight - el.clientHeight <= AT_END_SLACK;
}
