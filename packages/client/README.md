# @agentcode/client

The TypeScript client the web UI and the desktop app build on: transports, typed
calls, the handshake, reconnect with resubscribe and idempotent retry, the
session and server stores, and usage formatting. No user interface and no
framework dependency.

- Owner: work package **C13** (see `docs/build-plan.md` and `AGENTS.md`).
- Governed by: `docs/clients.md` sections 3 and 5; `docs/protocol.md`.

## Use

```ts
import { AgentClient, webSocketConnector } from "@agentcode/client";

const client = new AgentClient({
  connect: webSocketConnector("ws://127.0.0.1:7341/ws"),
  client: { name: "agentcode.web", version: "0.1.0", kind: "web" },
  token, // or pairingCode, redeemed before `initialize`; see onPaired
});
client.start();

const { session } = await client.call("session/create", { project_id, agent_id });
const store = client.session(session.id); // subscribes; resubscribes after reconnects
await client.call("turn/start", { session_id: session.id, input: [{ type: "text", text }] });

// React:
const view = useSyncExternalStore(store.subscribe, store.getSnapshot);
const status = useSyncExternalStore(client.status.subscribe, client.status.getSnapshot);
```

## Parts

- `transport/`: The `Transport` interface (one JSON-RPC message per text frame), `webSocketConnector`, and `createMemoryPair` / `memoryConnector` for tests.
- `client.ts`: `AgentClient`: typed `call` from `ClientMethods`, ids, timeouts, `AbortSignal` cancellation, typed `RpcError`s; the handshake (`auth/pair/redeem` then `initialize`); reconnect with backoff that resets only after a connection stayed up `stableAfterMs`; `status` store; optional keepalive.
- `calls.ts`: Calls in flight. Every mutating call carries an idempotency key; an unanswered call is sent again on the next connection with the same id and key.
- `subscriptions.ts`: Session subscriptions (resubscribe with the last `seq`, hold durable events while subscribing, resubscribe on a gap or `sync.lost`, snapshot when a replay has a gap) and the server feed (`server/subscribe`, then the lists; relisted after reconnects).
- `store/session-*.ts`: The session reducer (pure functions) and `SessionStore`. Follows `ac_client::SessionMirror`; tested against every scenario in `fixtures/`.
- `store/server-store.ts`: `ServerStore`: projects (always in the server's order, `projectOrder`: by `position`, then by name compared by code point as the server does, then id; archived ones included), sessions by project with status, agents with availability. `AgentClient.call` applies the answers to `project/reorder`, `project/update` and `session/update` to it (`applyServerReply`), so a change shows at once and in one piece; the server's events for it then change nothing.
- `usage/format.ts`: The six usage numbers as text; tested against `crates/ac-usage/format-vectors.json`.

Views are immutable and structurally shared: each part keeps its identity until
its content changes, and a store notifies only when the view's identity
changes.

Cancelling a call stops waiting for it; the protocol has no cancel message, so
the server may still act on it.

Check this package with `just check-pkg client`.
