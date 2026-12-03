// Opening a connection: `auth/pair/redeem` when the client has a pairing code and no
// token, then `initialize`.

import type {
  AuthTokenCreateResult,
  ClientCapabilities,
  ClientInfo,
  ErrorObject,
  InitializeParams,
  InitializeResult,
} from "@agentcode/protocol";
import { ClientError, RpcError } from "./errors.js";
import type { Transport } from "./transport/transport.js";

/** What the handshake of one connection produced. */
export interface Handshake {
  /** Counts connections made by this client, from 1. */
  readonly connection: number;
  /** The server's answer to `initialize`. */
  readonly initialize: InitializeResult;
  /**
   * The token obtained by redeeming the pairing code, on the connection that redeemed it.
   * The client uses it for every later reconnect and hands it to `onPaired`; the connection
   * status leaves it out, so showing or logging the status never shows the token.
   */
  readonly paired?: AuthTokenCreateResult;
}

/** What one handshake needs. */
export interface HandshakeInput {
  readonly transport: Transport;
  readonly connection: number;
  readonly client: ClientInfo;
  readonly protocol: number;
  readonly capabilities: ClientCapabilities;
  readonly token: string | undefined;
  /** A pairing code and the idempotency key used for every attempt to redeem it. */
  readonly pairing: { readonly code: string; readonly key: string } | undefined;
  /** Gives each request an id from the client's counter. */
  readonly nextId: () => number;
  readonly timeoutMs: number;
}

/** Sends one request on a transport and waits for its response, ignoring anything else. */
function rawCall(
  t: Transport,
  id: number,
  method: string,
  params: unknown,
  timeoutMs: number,
): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const done = (f: () => void) => {
      clearTimeout(timer);
      offMessage();
      offClose();
      f();
    };
    const timer = setTimeout(
      () => done(() => reject(new ClientError("timeout", `${method} timed out`))),
      timeoutMs,
    );
    const offMessage = t.onMessage((text) => {
      let msg: { id?: unknown; result?: unknown; error?: ErrorObject };
      try {
        msg = JSON.parse(text) as typeof msg;
      } catch {
        return;
      }
      if (msg === null || typeof msg !== "object" || msg.id !== id) return;
      if (msg.error !== undefined) {
        const e = msg.error;
        done(() => reject(new RpcError(method, e.code, e.message, e.data)));
      } else {
        done(() => resolve(msg.result));
      }
    });
    const offClose = t.onClose((info) =>
      done(() =>
        reject(
          new ClientError("disconnected", `connection closed during ${method}: ${info.reason}`),
        ),
      ),
    );
    try {
      t.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
    } catch (error) {
      done(() => reject(new ClientError("disconnected", String(error))));
    }
  });
}

/**
 * Runs the handshake on a fresh transport. Rejects with an `RpcError` when the server
 * refuses (bad token or pairing code: the client stops), with a `protocol` error when the
 * server answers with a protocol this client does not speak, and with other errors when
 * the connection fails (the client retries).
 */
export async function handshake(input: HandshakeInput): Promise<Handshake> {
  const t = input.transport;
  let token = input.token;
  let paired: AuthTokenCreateResult | undefined;
  if (token === undefined && input.pairing !== undefined) {
    paired = (await rawCall(
      t,
      input.nextId(),
      "auth/pair/redeem",
      {
        code: input.pairing.code,
        client_name: input.client.name,
        idempotency_key: input.pairing.key,
      },
      input.timeoutMs,
    )) as AuthTokenCreateResult;
    token = paired.secret;
  }
  const params: InitializeParams = {
    protocol: input.protocol,
    client: input.client,
    capabilities: input.capabilities,
  };
  if (token !== undefined) params.token = token;
  const init = (await rawCall(
    t,
    input.nextId(),
    "initialize",
    params,
    input.timeoutMs,
  )) as InitializeResult;
  if (
    init === null ||
    typeof init !== "object" ||
    typeof init.protocol !== "number" ||
    init.protocol < 1 ||
    init.protocol > input.protocol
  ) {
    throw new ClientError("protocol", `the server answered with an unsupported protocol`);
  }
  const out: Handshake = { connection: input.connection, initialize: init };
  return paired === undefined ? out : { ...out, paired };
}
