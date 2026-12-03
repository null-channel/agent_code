// Walks a transcript the way fixtures/README.md describes, feeding one session store per
// client and subscribed session.

import type { AnyEvent, SessionId } from "@agentcode/protocol";
import { SessionStore } from "../store/session-store.js";
import { type Transcript, viewJson } from "./fixtures.js";

interface Pending {
  method: string;
  sessionId: string | undefined;
}

export interface TranscriptRun {
  /** (client, session) in order of first subscribe. */
  order: [string, string][];
  finals: Map<string, unknown>;
  checkpoints: Map<string, Record<string, unknown>>;
  stores: Map<string, SessionStore>;
}

export const key = (client: string, session: string) => `${client}/${session}`;

/**
 * Walks a transcript the way fixtures/README.md describes. With `applyReplies`, replies to
 * other calls about a held session also go to its store (`SessionStore.applyReply`), as
 * `AgentClient` does.
 */
export function runTranscript(t: Transcript, applyReplies = false): TranscriptRun {
  const stores = new Map<string, SessionStore>();
  const order: [string, string][] = [];
  const checkpoints = new Map<string, Record<string, unknown>>();
  const pending = new Map<string, Pending>();
  const ofClient = (client: string) =>
    order.filter(([c]) => c === client).map(([c, s]) => stores.get(key(c, s)) as SessionStore);

  for (const r of t.records) {
    if (r.type === "mark") {
      if (r.kind !== "checkpoint") continue;
      for (const [c, s] of order.filter(([c]) => c === r.client)) {
        const views = checkpoints.get(key(c, s)) ?? {};
        views[r.name] = viewJson((stores.get(key(c, s)) as SessionStore).getSnapshot());
        checkpoints.set(key(c, s), views);
      }
      continue;
    }
    const msg = r.message;
    if (r.dir === "to_server") {
      if (msg.id === undefined || typeof msg.method !== "string") continue;
      const params = msg.params as { session_id?: string } | undefined;
      pending.set(`${r.client}/${r.conn}/${JSON.stringify(msg.id)}`, {
        method: msg.method,
        sessionId: params?.session_id,
      });
      continue;
    }
    if (msg.method === "event") {
      for (const store of ofClient(r.client)) store.applyEvent(msg.params as AnyEvent);
      continue;
    }
    if (msg.id === undefined) continue;
    const id = `${r.client}/${r.conn}/${JSON.stringify(msg.id)}`;
    const p = pending.get(id);
    pending.delete(id);
    if (p === undefined || p.sessionId === undefined || !("result" in msg)) continue;
    const k = key(r.client, p.sessionId);
    if (p.method === "session/subscribe") {
      let store = stores.get(k);
      if (store === undefined) {
        store = new SessionStore(p.sessionId as SessionId);
        stores.set(k, store);
        order.push([r.client, p.sessionId]);
      }
      store.applySubscribeResult(msg.result as never);
    } else if (p.method === "session/items") {
      stores.get(k)?.applyPage(msg.result as never);
    } else if (applyReplies) {
      stores.get(k)?.applyReply(p.method, msg.result);
    }
  }
  const finals = new Map<string, unknown>();
  for (const [c, s] of order) {
    finals.set(key(c, s), viewJson((stores.get(key(c, s)) as SessionStore).getSnapshot()));
  }
  return { order, finals, checkpoints, stores };
}
