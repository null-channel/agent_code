// Hint mode (`f`): a short label on everything on screen that can be clicked or typed into.
// Typing a label activates its control: a button or link is clicked, a field gets the caret.
// In a dialog only the dialog's controls are labelled. A view can ask for hints over a set
// of its own elements (the links of a row).

import { isShown, KEY_ATTRS, takesText } from "./dom";

/** Letters for labels: the home row first, none that reads like another. */
export const HINT_ALPHABET = "sadfjklewcmpgh";

const TARGETS = [
  "a[href]",
  "button",
  "input:not([type=hidden])",
  "select",
  "textarea",
  "summary",
  '[contenteditable="true"]',
  '[contenteditable=""]',
  '[role="button"]',
  '[role="link"]',
  '[role="tab"]',
  '[role="checkbox"]',
  '[role="switch"]',
  '[role="radio"]',
  '[role="option"]',
  '[role^="menuitem"]',
  `[${KEY_ATTRS.hint}]`,
].join(", ");

export interface HintTarget {
  readonly el: HTMLElement;
  readonly label: string;
  /** Where to draw the label, in viewport pixels. */
  readonly top: number;
  readonly left: number;
}

/** Whether `el` can be activated now: enabled and shown. */
function usable(el: HTMLElement): boolean {
  if (el.matches(":disabled") || el.getAttribute("aria-disabled") === "true") return false;
  return isShown(el);
}

/** Whether `el` is at least partly inside the window (always, where the page has no layout). */
function onScreen(el: HTMLElement): boolean {
  const r = el.getBoundingClientRect();
  if (r.width === 0 && r.height === 0 && r.top === 0 && r.left === 0) {
    // No layout at all (a test page): count it as shown. A real page gives it a box.
    return document.documentElement.getBoundingClientRect().height === 0;
  }
  const vh = window.innerHeight || document.documentElement.clientHeight;
  const vw = window.innerWidth || document.documentElement.clientWidth;
  return r.bottom > 0 && r.right > 0 && r.top < vh && r.left < vw;
}

/** The controls in `root` that hint mode labels, in document order. */
export function hintTargets(root: ParentNode): HTMLElement[] {
  const seen = new Set<HTMLElement>();
  const out: HTMLElement[] = [];
  for (const el of root.querySelectorAll<HTMLElement>(TARGETS)) {
    if (seen.has(el) || !usable(el) || !onScreen(el)) continue;
    // A label inside a button (a link inside a link) is the same control.
    const outer = el.parentElement?.closest<HTMLElement>("a[href], button");
    if (outer != null && seen.has(outer)) continue;
    seen.add(el);
    out.push(el);
  }
  return out;
}

/**
 * `n` labels, all of the same length so that none is the beginning of another: single
 * letters while they suffice, then pairs, then triples.
 */
export function hintLabels(n: number, alphabet: string = HINT_ALPHABET): string[] {
  const letters = alphabet.split("");
  let labels = [...letters];
  while (labels.length < n) labels = labels.flatMap((l) => letters.map((m) => l + m));
  return labels.slice(0, n);
}

/** Labels `targets`, placed at each one's top left corner. */
export function labelTargets(targets: readonly HTMLElement[]): HintTarget[] {
  const labels = hintLabels(targets.length);
  return targets.map((el, i) => {
    const r = el.getBoundingClientRect();
    return { el, label: labels[i] as string, top: Math.max(0, r.top), left: Math.max(0, r.left) };
  });
}

/** Activates what a hint was on: a field gets the caret, anything else is clicked. */
export function activateHint(el: HTMLElement): void {
  if (!el.isConnected) return;
  el.focus({ preventScroll: true });
  if (takesText(el) || el instanceof HTMLSelectElement) return;
  el.click();
}
