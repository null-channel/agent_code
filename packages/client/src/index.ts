// @agentcode/client: the TypeScript client the web UI and the desktop app build on.
// Transports, typed calls, the handshake, reconnect with resubscribe and idempotent retry,
// the session and server stores, and usage formatting. No UI and no framework.

export {
  type Backoff,
  backoffAllows,
  backoffDelay,
  DEFAULT_BACKOFF,
  newIdempotencyKey,
} from "./backoff.js";
export type { CallOptions } from "./calls.js";
export { AgentClient } from "./client.js";
export {
  ClientError,
  type ClientErrorKind,
  errorCodeName,
  isClientError,
  isRpcError,
  RpcError,
} from "./errors.js";
export type { Handshake } from "./handshake.js";
export type { CallArgs, ClientOptions, ConnectionStatus } from "./options.js";
export {
  applyServerEvent,
  applyServerReply,
  compareCodePoints,
  emptyServerView,
  projectOrder,
  ServerStore,
  type ServerView,
} from "./store/server-store.js";
export {
  type Applied,
  applyEvent,
  applyPage,
  applyReplay,
  applyReply,
  applySnapshot,
  applySubscribeResult,
  type Step,
  skipEvent,
} from "./store/session-reducer.js";
export { SessionStore } from "./store/session-store.js";
export {
  allItems,
  emptyView,
  getItem,
  getTurn,
  inProgressItems,
  type OrphanGroup,
  oldestItem,
  type SessionView,
  type SyncState,
  type TurnView,
} from "./store/session-view.js";
export { deepEqual, share } from "./store/share.js";
export { type ReadableStore, ValueStore } from "./store/store.js";
export { createMemoryPair, type MemoryPair, memoryConnector } from "./transport/memory.js";
export type { CloseInfo, Connector, Transport, TransportState } from "./transport/transport.js";
export {
  type WebSocketConstructor,
  type WebSocketLike,
  type WebSocketOptions,
  webSocketConnector,
} from "./transport/websocket.js";
export * from "./usage/format.js";
