// The seam between the bridge and the Claude Agent SDK. Everything the bridge uses from
// @anthropic-ai/claude-agent-sdk goes through `ClaudeSdk`, so tests feed hand-written message
// streams instead of starting Claude. Built against @anthropic-ai/claude-agent-sdk 0.3.334.

import type {
  ForkSessionOptions,
  ForkSessionResult,
  GetSessionInfoOptions,
  GetSessionMessagesOptions,
  Options,
  Query,
  SDKMessage,
  SDKSessionInfo,
  SDKUserMessage,
  SessionMessage,
} from "@anthropic-ai/claude-agent-sdk";

/** The part of the SDK's `Query` the bridge uses. A real `Query` satisfies it. */
export type ClaudeQuery = AsyncIterable<SDKMessage> &
  Pick<
    Query,
    | "interrupt"
    | "setModel"
    | "setPermissionMode"
    | "applyFlagSettings"
    | "initializationResult"
    | "rewindFiles"
    | "close"
  >;

/** The SDK functions the bridge calls. */
export interface ClaudeSdk {
  /** `query()` in streaming input mode. */
  query(params: { prompt: AsyncIterable<SDKUserMessage>; options: Options }): ClaudeQuery;
  /** Copies a session's transcript into a new session (optionally up to a message). */
  forkSession(sessionId: string, options?: ForkSessionOptions): Promise<ForkSessionResult>;
  /** Reads a session's messages from its transcript. */
  getSessionMessages(
    sessionId: string,
    options?: GetSessionMessagesOptions,
  ): Promise<SessionMessage[]>;
  /** Reads one session's metadata; `undefined` when there is no such session. */
  getSessionInfo(
    sessionId: string,
    options?: GetSessionInfoOptions,
  ): Promise<SDKSessionInfo | undefined>;
}

/** Loads the real SDK. Imported lazily so tests never load it. */
export async function loadClaudeSdk(): Promise<ClaudeSdk> {
  const sdk = await import("@anthropic-ai/claude-agent-sdk");
  return {
    query: (params) => sdk.query(params),
    forkSession: (id, options) => sdk.forkSession(id, options),
    getSessionMessages: (id, options) => sdk.getSessionMessages(id, options),
    getSessionInfo: (id, options) => sdk.getSessionInfo(id, options),
  };
}
