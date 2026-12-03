// Every recorded scenario in fixtures/ played through a real AgentClient whose transport is
// the desktop's link over a faked Tauri channel: requests, replies, streamed notifications,
// recorded disconnects (each reconnect opens a new link) and paging. The client's session
// stores must reach the recorded views. `errors` (a call before initialize) and
// `server_feed` (no session views) are left out, as in packages/client.

import { AgentClient, type SessionStore } from "@agentcode/client";
import type { SessionId } from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { FakeHost, installBridge, waitFor } from "./test/fake-host";
import { loadIndex, loadTranscript, loadViews, ReplayServer, viewJson } from "./test/fixtures";
import { linkConnector } from "./transport";

const SKIP = new Set(["errors", "server_feed"]);

describe("every fixture through the link transport", () => {
  for (const scenario of loadIndex().scenarios) {
    if (SKIP.has(scenario.name)) continue;
    const transcript = loadTranscript(scenario.transcript);
    for (const c of transcript.header.clients) {
      it(`${scenario.name} as ${c.label}`, async () => {
        const expected = loadViews(scenario.views).filter((v) => v.client === c.label);
        const stores = new Map<string, SessionStore>();
        const checkpoints = new Map<string, Record<string, unknown>>();
        const server = new ReplayServer(transcript, c.label, (name) => {
          for (const [sid, store] of stores) {
            const m = checkpoints.get(sid) ?? {};
            m[name] = viewJson(store.getSnapshot());
            checkpoints.set(sid, m);
          }
        });
        const host = new FakeHost();
        installBridge(host, (link) => server.accept(link.server));
        const client = new AgentClient({
          connect: linkConnector(host, { kind: "local" }),
          client: { name: c.name, version: "0.1.0", kind: c.kind as "desktop" },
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
          await waitFor(() => server.next === r, 4000);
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
        await waitFor(() => server.done, 4000);
        await server.idle();
        expect(server.errors).toEqual([]);
        for (const v of expected) {
          const store = stores.get(v.session_id);
          expect(store, v.session_id).toBeDefined();
          expect(checkpoints.get(v.session_id) ?? {}).toEqual(v.checkpoints);
          expect(viewJson((store as SessionStore).getSnapshot())).toEqual(v.final);
        }
        // Each recorded connection was a link of its own.
        const conns = new Set(
          transcript.records.filter((r) => r.client === c.label).map((r) => r.conn),
        );
        expect(server.connections).toBe(conns.size);
        client.close();
      });
    }
  }
});
