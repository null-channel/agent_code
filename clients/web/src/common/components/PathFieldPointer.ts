// When the directory field loses the focus to a press of the pointer, its list goes only after
// that press has become a click. The list takes room in the flow above the form's buttons, so
// removing it at the press would move a button out from under the pointer before the release,
// and the click would be lost (the inline form's "Add project", pressed with the list open).

import { type RefObject, useCallback, useEffect, useRef } from "react";

/** How long a press may take to become a click before the list goes anyway. */
const PRESS_LIMIT_MS = 600;

export interface HideAfterPointer {
  /** The field lost the focus. */
  readonly onBlur: () => void;
  /** The field has the focus again: nothing is left to hide. */
  readonly cancel: () => void;
}

export function useHideAfterPointer(
  focused: boolean,
  input: RefObject<HTMLElement | null>,
  hide: () => void,
): HideAfterPointer {
  const pressed = useRef(false);
  const pending = useRef<(() => void) | null>(null);
  const hideRef = useRef(hide);
  hideRef.current = hide;

  useEffect(() => {
    if (!focused) return;
    const press = () => {
      pressed.current = true;
    };
    const key = () => {
      pressed.current = false;
    };
    document.addEventListener("pointerdown", press, true);
    document.addEventListener("mousedown", press, true);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("pointerdown", press, true);
      document.removeEventListener("mousedown", press, true);
      document.removeEventListener("keydown", key, true);
    };
  }, [focused]);

  const cancel = useCallback(() => {
    pending.current?.();
    pending.current = null;
  }, []);

  useEffect(() => cancel, [cancel]);

  const onBlur = useCallback(() => {
    cancel();
    const byPointer = pressed.current;
    pressed.current = false;
    if (!byPointer) {
      hideRef.current();
      return;
    }
    let after: ReturnType<typeof setTimeout> | undefined;
    const done = () => {
      stop();
      // After the click has been handled.
      after = setTimeout(() => {
        pending.current = null;
        if (document.activeElement !== input.current) hideRef.current();
      }, 0);
    };
    const limit = setTimeout(done, PRESS_LIMIT_MS);
    const stop = () => {
      clearTimeout(limit);
      document.removeEventListener("click", done, true);
    };
    document.addEventListener("click", done, true);
    pending.current = () => {
      stop();
      clearTimeout(after);
    };
  }, [cancel, input]);

  return { onBlur, cancel };
}
