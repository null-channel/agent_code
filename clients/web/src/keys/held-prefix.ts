// A prefix can also be held while a view previews a choice. The sequence
// parser still handles the first pair, with its usual focus and modal rules.
import { topModal } from "./dom";
import { tokenOf } from "./notation";

interface Preview {
  move(key: string): void;
  finish(commit: boolean): void;
}

export class HeldPrefix {
  private down: string | null = null;
  private preview: Preview | null = null;
  private readonly consumed = new Set<string>();

  /** Remember a physical press separately from the parser's pending sequence. */
  press(key: string): void {
    this.down = key;
    this.consumed.add(key);
  }

  start(prefix: string, first: string, preview: Preview): boolean {
    if (this.down !== prefix) return false;
    this.preview = preview;
    this.consumed.add(first);
    preview.move(first);
    return true;
  }

  private end(commit: boolean): void {
    const preview = this.preview;
    this.preview = null;
    this.down = null;
    preview?.finish(commit);
  }

  readonly cancel = (): void => this.end(false);

  /** Keep auto-repeat from completing gg or spilling into the destination. */
  consume(event: KeyboardEvent): boolean {
    const key = event.key?.toLowerCase();
    // A fresh press also recovers from a keyup missed while unfocused.
    if (!event.repeat) this.consumed.delete(key);
    if (event.repeat && (key === this.down || (!this.preview && this.consumed.has(key)))) {
      return true;
    }
    if (!this.preview) return false;
    const token = tokenOf(event);
    if (token === "<Tab>" || event.altKey || event.metaKey || topModal()) {
      this.cancel();
      return false;
    }
    if (token === "<Esc>") this.cancel();
    else if (token !== null) {
      this.consumed.add(key);
      this.preview.move(token);
    }
    return true;
  }

  attach(win: Window, dropPending: () => void): () => void {
    const release = (e: KeyboardEvent) => {
      const key = e.key?.toLowerCase();
      this.consumed.delete(key);
      if (key === this.down) this.end(!!this.preview && !topModal() && !win.document.hidden);
    };
    const interrupt = () => {
      if (this.down !== null) dropPending();
      this.cancel();
    };
    win.addEventListener("keyup", release, true);
    win.addEventListener("blur", interrupt);
    win.addEventListener("hashchange", interrupt);
    win.addEventListener("pointerdown", interrupt, true);
    win.addEventListener("focusin", interrupt, true);
    win.document.addEventListener("visibilitychange", interrupt);
    return () => {
      win.removeEventListener("keyup", release, true);
      win.removeEventListener("blur", interrupt);
      win.removeEventListener("hashchange", interrupt);
      win.removeEventListener("pointerdown", interrupt, true);
      win.removeEventListener("focusin", interrupt, true);
      win.document.removeEventListener("visibilitychange", interrupt);
      interrupt();
      this.consumed.clear();
    };
  }
}
