// The last session opened on each saved server. Browser tabs keep their own place
// while open. A fresh window starts from the persisted session unless opened at a link.

import { navigate, pathFromHash, pathOf } from "../router";
import type { SavedServer, ServerList } from "./servers";
import { SessionReviews } from "./session-reviews";

const storageKey = (id: string) => `agentcode.web.lastSession.${id}`;

export class ServerSessions {
  private readonly visits = new Map<string, { url: string; session: string }>();
  private restoring: string | null = null;
  readonly reviews: SessionReviews;
  readonly dispose: () => void;

  constructor(
    private readonly storage: Storage | null,
    servers: ServerList,
  ) {
    this.reviews = new SessionReviews(storage);
    let current = servers.current();
    let known = servers.getSnapshot().servers;
    if (current && window.location.hash === "") this.restore(current);
    this.dispose = servers.subscribe(() => {
      const next = servers.current();
      const list = servers.getSnapshot().servers;
      const urls = new Map(list.map((s) => [s.id, s.url]));
      for (const old of known) {
        if (!urls.has(old.id)) this.forget(old.id);
        if (urls.get(old.id) !== old.url) this.reviews.forget(old.id);
      }
      known = list;
      if (next?.id === current?.id && next?.url === current?.url) return;
      // A deep link may already be waiting when the first server is added.
      const hasDestination = current === null && pathFromHash(window.location.hash) !== "/";
      current = next;
      if (!hasDestination) this.restore(next);
    });
  }

  private last(server: SavedServer): string | null {
    const visit = this.visits.get(server.id);
    if (visit?.url === server.url) return visit.session;
    try {
      const stored = JSON.parse(this.storage?.getItem(storageKey(server.id)) ?? "null");
      return stored?.url === server.url && typeof stored.session === "string" && stored.session
        ? stored.session
        : null;
    } catch {
      return null;
    }
  }

  private restore(server: SavedServer | null): void {
    this.restoring = server && this.last(server);
    const current = pathFromHash(window.location.hash);
    // Project and session IDs belong to the old server. Shared pages such as Usage
    // and Settings can stay open when the new server has no remembered session.
    if (!this.restoring && !current.startsWith("/s/") && !current.startsWith("/p/")) return;
    const path = this.restoring ? pathOf("s", this.restoring) : "/";
    if (current !== path) navigate(path, { replace: true });
  }

  opened(server: SavedServer, session: string): void {
    this.restoring = null;
    const previous = this.visits.get(server.id);
    if (previous?.url === server.url && previous.session === session) return;
    const visit = { url: server.url, session };
    this.visits.set(server.id, visit);
    try {
      this.storage?.setItem(storageKey(server.id), JSON.stringify(visit));
    } catch {
      // The in-memory visit still lasts until this window closes.
    }
  }

  missing(server: SavedServer, session: string): void {
    if (this.last(server) === session) this.forget(server.id);
    if (this.restoring === session && pathFromHash(window.location.hash) === pathOf("s", session)) {
      this.restoring = null;
      navigate("/", { replace: true });
    }
  }

  private forget(id: string): void {
    this.visits.delete(id);
    try {
      this.storage?.removeItem(storageKey(id));
    } catch {
      // Storage can be unavailable.
    }
  }
}
