// The key sequence parser: counts (`5j`, `3gt`, `12G`), sequences (`gg`, `<C-w>h`) and the
// keys typed so far. There are no timeouts: no sequence is the beginning of another, so a
// prefix waits for its next key for as long as it takes. `<Esc>` drops what is half typed.
//
// The parser knows nothing about what is bound: each key asks `match` which bindings the
// sequence typed so far completes, and whether any binding goes on from it.

import type { KeyToken } from "./notation";

/** What the bindings say about a sequence. */
export interface SequenceMatch<B> {
  /** Bindings whose keys are exactly this sequence, first to try first. */
  readonly exact: readonly B[];
  /** Whether some binding's keys start with this sequence and go on. */
  readonly longer: boolean;
}

/** What one key did. */
export type FeedResult =
  /** It ran a binding: the key is taken. */
  | { readonly kind: "ran" }
  /** It is part of a count or of an unfinished sequence: the key is taken, wait for more. */
  | { readonly kind: "pending" }
  /** It ended what was half typed without completing anything: the key is taken. */
  | { readonly kind: "dropped" }
  /** Nothing is bound to it: the key is left to the page. */
  | { readonly kind: "none" };

export class SequenceParser<B> {
  private count = "";
  private keys: KeyToken[] = [];

  /** The keys typed so far, the count first, as written (`3g`, `<C-w>`). */
  pending(): readonly KeyToken[] {
    return this.count === "" ? this.keys : [this.count, ...this.keys];
  }

  /** Whether a count or a sequence is half typed. */
  isPending(): boolean {
    return this.count !== "" || this.keys.length > 0;
  }

  /** Drops what is half typed. */
  reset(): void {
    this.count = "";
    this.keys = [];
  }

  /**
   * Feeds one key. `run` is called for each exact binding in turn until one takes the key
   * (returns true); a binding that declines lets the next one try.
   */
  feed(
    token: KeyToken,
    match: (keys: readonly KeyToken[]) => SequenceMatch<B>,
    run: (binding: B, count: number | null) => boolean,
  ): FeedResult {
    const wasPending = this.isPending();
    if (token === "<Esc>") {
      this.reset();
      return wasPending ? { kind: "dropped" } : { kind: "none" };
    }
    // A count: 1 to 9 start one, 0 goes on with one; only before the sequence's first key.
    if (this.keys.length === 0 && /^[0-9]$/.test(token) && (token !== "0" || this.count !== "")) {
      const asKey = match([token]);
      // A digit bound on its own (none is today) is a key, not a count, when no count is typed.
      if (this.count !== "" || (asKey.exact.length === 0 && !asKey.longer)) {
        if (this.count.length < 6) this.count += token;
        return { kind: "pending" };
      }
    }
    const keys = [...this.keys, token];
    const found = match(keys);
    const count = this.count === "" ? null : Number(this.count);
    for (const binding of found.exact) {
      if (run(binding, count)) {
        this.reset();
        return { kind: "ran" };
      }
    }
    if (found.longer) {
      this.keys = keys;
      return { kind: "pending" };
    }
    this.reset();
    return wasPending ? { kind: "dropped" } : { kind: "none" };
  }
}
