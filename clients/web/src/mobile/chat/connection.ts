import type { AgentClient, CallOptions } from "@agentcode/client";
import { ClientError } from "@agentcode/client";

/** Act on the current connection. A turn action must not be replayed against a later turn. */
export async function onCurrentConnection<T>(
  client: AgentClient,
  call: (options: CallOptions) => Promise<T>,
): Promise<T> {
  const status = client.status.getSnapshot();
  if (status.state !== "connected") throw new ClientError("disconnected", "Connection lost.");
  const abort = new AbortController();
  const unsubscribe = client.status.subscribe(() => {
    const next = client.status.getSnapshot();
    if (next.state !== "connected" || next.handshake.connection !== status.handshake.connection) {
      abort.abort();
    }
  });
  try {
    return await call({ signal: abort.signal });
  } finally {
    unsubscribe();
  }
}
