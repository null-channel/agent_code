// A minimal external store: an immutable snapshot plus listeners, in the shape React's
// `useSyncExternalStore(store.subscribe, store.getSnapshot)` expects.

/** Something a UI can read and watch. */
export interface ReadableStore<T> {
  /** The current snapshot. The same object until its content changes. */
  getSnapshot(): T;
  /**
   * Calls `listener` after each change of the snapshot's identity. Returns a function that
   * removes it.
   */
  subscribe(listener: () => void): () => void;
}

/** A store holding one value; `set` notifies only when the value's identity changes. */
export class ValueStore<T> implements ReadableStore<T> {
  private value: T;
  private readonly listeners = new Set<() => void>();

  constructor(initial: T) {
    this.value = initial;
  }

  // Arrow properties so they can be passed unbound, as `useSyncExternalStore` does.
  readonly getSnapshot = (): T => this.value;

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  /**
   * Replaces the value. Returns true when it changed. A listener that throws does not stop
   * the others or the caller (the client's message handling); its error is rethrown on a
   * microtask, so it is still reported as uncaught.
   */
  set(next: T): boolean {
    if (Object.is(next, this.value)) return false;
    this.value = next;
    for (const listener of [...this.listeners]) {
      try {
        listener();
      } catch (error) {
        queueMicrotask(() => {
          throw error;
        });
      }
    }
    return true;
  }
}
