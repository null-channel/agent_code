// Media queries as React state, for layout that CSS alone cannot express (a disclosure that
// starts closed on small screens).

import { useEffect, useState } from "react";

/** A window too short for everything at once; the `short:` variant in styles.css. */
export const SHORT_SCREEN = "(max-height: 700px)";
/** Narrower than Tailwind's `sm`. */
export const NARROW_SCREEN = "(max-width: 639px)";
/** Tailwind's `md` and up: the sidebar is a column, not a drawer. */
export const MEDIUM_SCREEN = "(min-width: 768px)";

function matches(query: string): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(query).matches
    : false;
}

/** Whether `query` matches now; follows changes (a resized window, a turned phone). */
export function useMediaQuery(query: string): boolean {
  const [on, setOn] = useState(() => matches(query));
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const list = window.matchMedia(query);
    const update = () => setOn(list.matches);
    update();
    list.addEventListener("change", update);
    return () => list.removeEventListener("change", update);
  }, [query]);
  return on;
}
