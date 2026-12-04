// Whether a focus came from the keyboard, as CSS's `:focus-visible` decides: a hint shown on
// focus is for someone who cannot hover, and a mouse click that focuses a link must not pop
// up a second copy of what its `title` shows. The browser's own answer is used where it has
// one; the last input (a pointer press, or a key) decides as well, because a page without
// that heuristic (jsdom) calls every focus visible.

let pointer = false;

function install(): void {
  if (typeof document === "undefined") return;
  const onPointer = () => {
    pointer = true;
  };
  document.addEventListener("pointerdown", onPointer, true);
  document.addEventListener("mousedown", onPointer, true);
  document.addEventListener(
    "keydown",
    () => {
      pointer = false;
    },
    true,
  );
}
install();

/** Whether `el`, which has just been focused, shows its focus: the keyboard moved it there. */
export function focusIsVisible(el: Element): boolean {
  if (pointer) return false;
  try {
    return el.matches(":focus-visible");
  } catch {
    // A browser without the selector: the last input was not a pointer.
    return true;
  }
}
