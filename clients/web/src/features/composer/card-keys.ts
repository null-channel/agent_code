// The keys inside an open request card, after `r` (docs/keyboard.md 3.4): `j` `k` move over
// its parts and options (what Tab reaches in it), Enter chooses, `i` types an answer or a
// note, Esc leaves the card for where the cursor was. Esc in one of its fields goes back to
// the card. Enter on a question's choice chooses it (it does not send the form).

import { type KeyboardEvent, type RefObject, useCallback } from "react";
import { focusMainArea, isTextField, tabbables } from "../../common/hooks/focus";
import { type KeyContext, useKeys, useKeysEnabled } from "../../common/hooks/keys";
import { CARD_KEYS } from "./request-keys";

/** The card's parts and options, in order. */
function stops(card: HTMLElement): HTMLElement[] {
  return tabbables(card);
}

/** Puts the cursor in the card: its first option, else its first part, else the card. */
export function enterCard(card: HTMLElement | null): void {
  if (card === null) return;
  const option = card.querySelector<HTMLElement>("[data-option-kind]:not(:disabled)");
  const target = option ?? stops(card)[0] ?? card;
  target.focus();
  target.scrollIntoView?.({ block: "nearest" });
}

export interface CardKeysOptions {
  readonly card: RefObject<HTMLElement | null>;
  /** Live only while the request is open. */
  readonly open: boolean;
  /** Where the cursor goes when it leaves the card. */
  readonly leave: () => void;
}

/** Leaves a card: back to where the cursor came from, else the main area. */
export function leaveTo(back: HTMLElement | null): void {
  if (back?.isConnected) back.focus({ preventScroll: true });
  else focusMainArea();
}

export function useCardKeys(o: CardKeysOptions): (e: KeyboardEvent<HTMLElement>) => void {
  const enabled = useKeysEnabled();
  const { card } = o;

  const move = (ctx: KeyContext, by: number) => {
    const el = card.current;
    if (el === null) return;
    const list = stops(el);
    if (list.length === 0) return;
    const at = list.findIndex((s) => s === ctx.target || s.contains(ctx.target));
    const n = ctx.count ?? 1;
    const next = at < 0 ? (by > 0 ? 0 : list.length - 1) : at + by * n;
    const target = list[Math.max(0, Math.min(list.length - 1, next))];
    target?.focus();
    target?.scrollIntoView?.({ block: "nearest" });
  };

  const type = (ctx: KeyContext) => {
    const el = card.current;
    if (el === null) return;
    const field = () =>
      Array.from(el.querySelectorAll<HTMLElement>("input, textarea")).find(
        (f) => isTextField(f) && !(f as HTMLInputElement).disabled,
      );
    const found = field();
    if (found !== undefined) {
      found.focus();
      return;
    }
    // The note is behind its button until asked for.
    const add = Array.from(el.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.dataset.addNote !== undefined && !b.disabled,
    );
    if (add === undefined) {
      ctx.say("Nothing to type here");
      return;
    }
    add.click();
    requestAnimationFrame(() => field()?.focus());
  };

  useKeys(
    CARD_KEYS,
    {
      keys: {
        j: (ctx) => move(ctx, 1),
        k: (ctx) => move(ctx, -1),
        // On the card itself (as `gr` leaves it): into its options. On a button the engine
        // leaves Enter to the button.
        "<CR>": (ctx) => {
          if (ctx.target !== card.current) return false;
          enterCard(card.current);
          return true;
        },
        i: type,
        "<Esc>": () => o.leave(),
      },
    },
    { scope: card, enabled: enabled && o.open },
  );

  // Esc in one of the card's fields goes back to the card (marked handled, so the engine
  // does not leave for the conversation); Enter on a question's choice chooses it.
  return useCallback(
    (e: KeyboardEvent<HTMLElement>) => {
      if (!enabled || !o.open || e.defaultPrevented || e.nativeEvent.isComposing) return;
      const target = e.target as HTMLElement;
      if (e.key === "Escape" && isTextField(target)) {
        e.preventDefault();
        card.current?.focus();
        return;
      }
      if (
        e.key === "Enter" &&
        target instanceof HTMLInputElement &&
        (target.type === "radio" || target.type === "checkbox")
      ) {
        e.preventDefault();
        target.click();
      }
    },
    [enabled, o.open, card],
  );
}
