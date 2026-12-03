// Every scenario in fixtures/ played through a real AgentClient over the in-memory transport:
// the test makes the recorded calls; the client subscribes, resubscribes after recorded
// disconnects and sync.lost, and pages by itself. Its stores must reach the expected views.
// `errors` (a call before initialize) and `server_feed` (no session views) are left out.

import type { SessionId } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { AgentClient } from "./client.js";
import type { SessionStore } from "./store/session-store.js";
import { waitFor } from "./test/fake-server.js";
import { loadIndex, loadTranscript, loadViews, viewJson } from "./test/fixtures.js";
import { ReplayServer } from "./test/replay-server.js";

const SKIP = new Set(["errors", "server_feed"]);

describe("every fixture through the real client", () => {
  for (const scenario of loadIndex().scenarios) {
    if (SKIP.has(scenario.name)) continue;
    const transcript = loadTranscript(scenario.transcript);
    for (const c of transcript.header.clients) {
      it(`${scenario.name} as ${c.label}`, async () => {
        const expected = loadViews(scenario.views).views.filter((v) => v.client === c.label);
        const stores = new Map<string, SessionStore>();
        const checkpoints = new Map<string, Record<string, unknown>>();
        const server = new ReplayServer(transcript, c.label, (name) => {
          for (const [sid, store] of stores) {
            const m = checkpoints.get(sid) ?? {};
            m[name] = viewJson(store.getSnapshot());
            checkpoints.set(sid, m);
          }
        });
        const client = new AgentClient({
          connect: server.connector,
          client: { name: c.name, version: "0.1.0", kind: c.kind as "web" },
          backoff: { initialMs: 1, jitter: false },
        });
        client.start();
        const mine = transcript.records.filter(
          (r) => r.client === c.label && r.type === "message" && r.dir === "to_server",
        );
        for (const r of mine) {
          if (r.type !== "message") continue;
          const method = r.message.method as string;
          const params = (r.message.params ?? {}) as Record<string, unknown>;
          const sid = params.session_id as SessionId | undefined;
          if (method === "initialize") continue;
          if (method === "session/subscribe" && sid !== undefined && stores.has(sid)) continue;
          await waitFor(() => server.next === r, 2000);
          if (method === "session/subscribe") {
            if (sid !== undefined && !stores.has(sid)) {
              stores.set(sid, client.session(sid, params.window as never));
            }
            continue;
          }
          if (method === "session/items" && sid !== undefined) {
            void client.loadOlder(sid, params.limit as number | undefined);
            continue;
          }
          const { idempotency_key: _k, ...rest } = params;
          client.callRaw(method, rest).catch(() => {});
        }
        await waitFor(() => server.done, 2000);
        await server.idle();
        expect(server.errors).toEqual([]);
        for (const v of expected) {
          const store = stores.get(v.session_id);
          expect(store, v.session_id).toBeDefined();
          expect(checkpoints.get(v.session_id) ?? {}).toEqual(v.checkpoints);
          expect(viewJson((store as SessionStore).getSnapshot())).toEqual(v.final);
        }
        client.close();
      });
    }
  }
});
