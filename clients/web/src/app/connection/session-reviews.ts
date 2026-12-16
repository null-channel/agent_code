// Remember work from the moment it starts. That covers a turn finishing while the
// app is closed, without treating a rename or an old idle session as new output.
import { type ServerStore, ValueStore } from "@agentcode/client";
import type { SessionSummary } from "@agentcode/protocol";

const storageKey = (id: string) => `agentcode.web.pending.${id}`;

export function isUnread(session: SessionSummary, pending: ReadonlySet<string>): boolean {
  return (session.status === "idle" || session.status === "closed") && pending.has(session.id);
}

export class SessionReviews {
  readonly pending = new ValueStore<ReadonlySet<string>>(new Set());
  private readonly memory = new Map<string, ReadonlySet<string>>();
  private key = "";

  constructor(private readonly storage: Storage | null) {}

  private read(): ReadonlySet<string> {
    try {
      const raw = this.storage?.getItem(this.key);
      if (raw === null) return new Set();
      if (raw !== undefined) {
        const ids: unknown = JSON.parse(raw);
        if (Array.isArray(ids)) return new Set(ids.filter((id) => typeof id === "string"));
      }
    } catch {
      // Fall back to the current window when storage is unavailable.
    }
    return this.memory.get(this.key) ?? new Set();
  }

  private save(ids: Set<string>): void {
    this.memory.set(this.key, ids);
    this.pending.set(ids);
    try {
      if (ids.size === 0) this.storage?.removeItem(this.key);
      else this.storage?.setItem(this.key, JSON.stringify([...ids]));
    } catch {
      // The in-memory set still works.
    }
  }

  // Observe the feed directly so even a turn that starts and finishes between
  // React renders is recorded, including sessions hidden by search or a fold.
  watch(serverId: string, store: ServerStore): () => void {
    this.key = storageKey(serverId);
    this.pending.set(this.read());
    const update = () => {
      const view = store.getSnapshot();
      if (view.sync !== "synced") return;
      const prev = this.pending.getSnapshot();
      const next = new Set<string>();
      for (const s of view.sessions) {
        if (s.archived || s.status === "error") continue;
        if (s.status === "running" || s.status === "waiting" || prev.has(s.id)) next.add(s.id);
      }
      if (next.size !== prev.size || [...next].some((id) => !prev.has(id))) this.save(next);
    };
    update();
    const unsubscribe = store.subscribe(update);
    const onStorage = (e: StorageEvent) => {
      if (e.storageArea === this.storage && e.key === this.key) this.pending.set(this.read());
    };
    window.addEventListener("storage", onStorage);
    return () => {
      unsubscribe();
      window.removeEventListener("storage", onStorage);
    };
  }

  forget(serverId: string): void {
    const key = storageKey(serverId);
    this.memory.delete(key);
    try {
      this.storage?.removeItem(key);
    } catch {
      // Storage can be unavailable.
    }
  }

  reviewed(id: string): void {
    const next = new Set(this.pending.getSnapshot());
    if (next.delete(id)) this.save(next);
  }
}
