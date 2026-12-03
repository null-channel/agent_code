// The client's options, its connection status, and the argument types of `call`.

import type {
  AuthTokenCreateResult,
  ClientCapabilities,
  ClientInfo,
  ClientMethodName,
  ClientParams,
} from "@agentcode/protocol";
import type { Backoff } from "./backoff.js";
import type { CallOptions } from "./calls.js";
import type { Handshake } from "./handshake.js";
import type { Connector } from "./transport/transport.js";

/** The state of the client's connection, for a status line. */
export type ConnectionStatus =
  /** Created, `start()` not called yet. */
  | { readonly state: "idle" }
  /** Opening a transport and handshaking. Calls made now wait. */
  | { readonly state: "connecting"; readonly attempt: number }
  /** Connected and initialised. Subscriptions are being restored. */
  | { readonly state: "connected"; readonly handshake: Handshake }
  /**
   * Not connected. `retryInMs` is when the next attempt starts, or null when the client
   * has stopped for good (the server refused it, or the backoff ran out).
   */
  | {
      readonly state: "disconnected";
      readonly reason: string;
      readonly retryInMs: number | null;
      readonly attempt: number;
    }
  /** Closed by `close()`. */
  | { readonly state: "closed" };

/** How a client connects and behaves. */
export interface ClientOptions {
  /** Opens a transport: `webSocketConnector(url)` in a browser, `memoryConnector` in tests. */
  readonly connect: Connector;
  /** Who the client is; sent in `initialize` and used to name a paired token. */
  readonly client: ClientInfo;
  /** The access token (`act_...`). */
  readonly token?: string;
  /** A one-time pairing code, redeemed before `initialize` when there is no token. */
  readonly pairingCode?: string;
  /** Called once a pairing code was redeemed; store `secret` to keep the token. */
  readonly onPaired?: (result: AuthTokenCreateResult) => void;
  /** Capabilities advertised in `initialize` (reserved in version 1). */
  readonly capabilities?: ClientCapabilities;
  /** The highest protocol version to offer. Defaults to `PROTOCOL_VERSION`. */
  readonly protocol?: number;
  /** Default timeout of a call, from the moment it is made, in ms. Default 30 000. */
  readonly callTimeoutMs?: number;
  /** How long opening a transport plus the handshake may take, in ms. Default 10 000. */
  readonly handshakeTimeoutMs?: number;
  /** Delays between reconnect attempts. */
  readonly backoff?: Partial<Backoff>;
  /**
   * How long a connection must stay up before the backoff starts again from its first
   * delay, in ms. A connection that drops sooner counts as a failed attempt. Default 10 000.
   */
  readonly stableAfterMs?: number;
  /** When set, sends `ping` at this interval; a ping unanswered by the next one drops the connection. */
  readonly keepaliveMs?: number;
  /** Random source for jitter, in [0, 1). Defaults to `Math.random`. */
  readonly random?: () => number;
}

/** Arguments of `call`: params are optional when every field of them is. */
export type CallArgs<M extends ClientMethodName> =
  // biome-ignore lint/complexity/noBannedTypes: `{}` tests that every member is optional.
  {} extends ClientParams<M>
    ? [params?: ClientParams<M>, options?: CallOptions]
    : [params: ClientParams<M>, options?: CallOptions];
