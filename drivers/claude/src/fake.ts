// A fake Claude Agent SDK for tests: no process, no network, no model. The messages the tests
// feed it are HAND-WRITTEN from the shapes documented in the SDK's TypeScript reference and its
// type declarations (@anthropic-ai/claude-agent-sdk 0.3.334, sdk.d.ts); they are not recordings
// of a real Claude session.

import type {
  ModelUsage,
  Options,
  SDKMessage,
  SDKSessionInfo,
  SDKUserMessage,
  SessionMessage,
} from "@anthropic-ai/claude-agent-sdk";
import type { Installation } from "./install.js";
import { AsyncQueue } from "./queue.js";
import type { ClaudeQuery, ClaudeSdk } from "./sdk.js";

type Init = Awaited<ReturnType<ClaudeQuery["initializationResult"]>>;

/** A hand-written initialization answer: two models, one command, a signed-in account. */
export function fakeInit(overrides: Partial<Init> = {}): Init {
  return {
    commands: [{ name: "compact", description: "Summarise the conversation", argumentHint: "" }],
    agents: [],
    output_style: "default",
    available_output_styles: ["default"],
    models: [
      {
        value: "default",
        displayName: "Default",
        description: "The recommended model",
        supportedEffortLevels: ["low", "medium", "high"],
      },
      { value: "haiku", displayName: "Haiku", description: "Fast", supportedEffortLevels: [] },
    ],
    account: {
      subscriptionType: "tier-sentinel",
      email: "person@example.invalid",
      apiProvider: "firstParty",
    },
    ...overrides,
  } as Init;
}

/** One fake `query()`: the test pushes messages; the bridge reads them. */
export class FakeQuery implements ClaudeQuery {
  readonly prompts: SDKUserMessage[] = [];
  readonly calls: string[] = [];
  closed = false;
  private readonly out = new AsyncQueue<SDKMessage>();
  private failure: Error | undefined;
  private wake: (() => void) | undefined;

  constructor(
    readonly options: Options,
    prompt: AsyncIterable<SDKUserMessage>,
    private readonly init: Promise<Init>,
  ) {
    void (async () => {
      for await (const m of prompt) {
        this.prompts.push(m);
        this.wake?.();
      }
    })();
  }

  /** Sends a message to the bridge. */
  emit(...messages: SDKMessage[]): void {
    for (const m of messages) this.out.push(m);
  }

  /** The process dies: iteration throws. */
  crash(message: string): void {
    this.failure = new Error(message);
    this.out.close();
  }

  /** Waits until the bridge has sent `n` prompts. */
  async waitForPrompts(n: number): Promise<void> {
    while (this.prompts.length < n) {
      await new Promise<void>((resolve) => {
        this.wake = resolve;
        setTimeout(resolve, 5);
      });
    }
  }

  async *[Symbol.asyncIterator](): AsyncIterator<SDKMessage> {
    for await (const m of this.out) yield m;
    if (this.failure !== undefined) throw this.failure;
  }

  async interrupt() {
    this.calls.push("interrupt");
    return undefined;
  }
  async setModel(model?: string) {
    this.calls.push(`setModel:${model ?? "<default>"}`);
  }
  async setPermissionMode(mode: Parameters<ClaudeQuery["setPermissionMode"]>[0]) {
    this.calls.push(`setPermissionMode:${mode}`);
    return { mode };
  }
  async applyFlagSettings(settings: Parameters<ClaudeQuery["applyFlagSettings"]>[0]) {
    this.calls.push(`applyFlagSettings:${JSON.stringify(settings)}`);
  }
  initializationResult() {
    return this.init;
  }
  async rewindFiles(id: string) {
    this.calls.push(`rewindFiles:${id}`);
    return { canRewind: true, filesChanged: [] };
  }
  close() {
    this.closed = true;
    this.out.close();
  }
}

/** The fake SDK. */
export class FakeSdk implements ClaudeSdk {
  readonly queries: FakeQuery[] = [];
  init: Promise<Init> = Promise.resolve(fakeInit());
  sessions = new Map<string, SessionMessage[]>();
  forks: { id: string; options: unknown }[] = [];
  /** What `getSessionInfo` answers per session (hand-written), ahead of `sessions`. */
  info = new Map<string, Partial<SDKSessionInfo>>();
  /** Every `getSessionInfo` call: the session id and the options. */
  infoCalls: { id: string; options: unknown }[] = [];
  /** `getSessionInfo` rejects this many more times. */
  infoFailures = 0;

  get last(): FakeQuery {
    const q = this.queries.at(-1);
    if (q === undefined) throw new Error("no query started");
    return q;
  }

  query(params: { prompt: AsyncIterable<SDKUserMessage>; options: Options }): FakeQuery {
    const q = new FakeQuery(params.options, params.prompt, this.init);
    this.queries.push(q);
    return q;
  }

  async forkSession(id: string, options?: unknown) {
    this.forks.push({ id, options });
    return { sessionId: "99999999-9999-4999-8999-999999999999" };
  }

  async getSessionMessages(id: string) {
    return this.sessions.get(id) ?? [];
  }

  async getSessionInfo(id: string, options?: unknown): Promise<SDKSessionInfo | undefined> {
    this.infoCalls.push({ id, options });
    if (this.infoFailures > 0) {
      this.infoFailures--;
      throw new Error("the transcript could not be read");
    }
    const info = this.info.get(id);
    if (info !== undefined) return { sessionId: id, summary: "", lastModified: 0, ...info };
    return this.sessions.has(id) ? { sessionId: id, summary: "", lastModified: 0 } : undefined;
  }
}

/** A fake installation: `claude` at /opt/claude/bin/claude, version 2.1.334. */
export function fakeInstall(installed = true): Installation {
  return {
    locate: async (explicit) => (installed ? (explicit ?? "/opt/claude/bin/claude") : undefined),
    version: async () => (installed ? "2.1.334" : undefined),
  };
}

/** Deterministic uuids: 00000000-0000-4000-8000-000000000001, ...2, ... */
export function uuids(): () => string {
  let n = 0;
  return () => `00000000-0000-4000-8000-${String(++n).padStart(12, "0")}`;
}

// ---- Hand-written SDK messages ----------------------------------------------------------

const base = { uuid: "11111111-1111-4111-8111-111111111111", session_id: "s" } as const;

/** `stream_event` message_start. */
export function messageStart(id: string, parent: string | null = null): SDKMessage {
  return {
    ...base,
    type: "stream_event",
    parent_tool_use_id: parent,
    event: {
      type: "message_start",
      message: { id, type: "message", role: "assistant", content: [] },
    },
  } as unknown as SDKMessage;
}

/** `stream_event` content_block_start. */
export function blockStart(
  index: number,
  block: Record<string, unknown>,
  parent: string | null = null,
): SDKMessage {
  return {
    ...base,
    type: "stream_event",
    parent_tool_use_id: parent,
    event: { type: "content_block_start", index, content_block: block },
  } as unknown as SDKMessage;
}

/** `stream_event` content_block_delta. */
export function blockDelta(
  index: number,
  delta: Record<string, unknown>,
  parent: string | null = null,
): SDKMessage {
  return {
    ...base,
    type: "stream_event",
    parent_tool_use_id: parent,
    event: { type: "content_block_delta", index, delta },
  } as unknown as SDKMessage;
}

/** `stream_event` content_block_stop. */
export function blockStop(index: number, parent: string | null = null): SDKMessage {
  return {
    ...base,
    type: "stream_event",
    parent_tool_use_id: parent,
    event: { type: "content_block_stop", index },
  } as unknown as SDKMessage;
}

/** A complete assistant message. */
export function assistant(
  id: string,
  content: Record<string, unknown>[],
  options: {
    parent?: string | null;
    model?: string;
    input?: number;
    error?: string;
    /** The prompt this message is the first reply to (`user_message_uuid`). */
    prompt?: string;
  } = {},
): SDKMessage {
  return {
    ...base,
    type: "assistant",
    parent_tool_use_id: options.parent ?? null,
    ...(options.error === undefined ? {} : { error: options.error }),
    ...(options.prompt === undefined ? {} : { user_message_uuid: options.prompt }),
    message: {
      id,
      type: "message",
      role: "assistant",
      model: options.model ?? "claude-opus-5-5",
      content,
      stop_reason: null,
      usage: {
        input_tokens: options.input ?? 100,
        output_tokens: 1,
        cache_read_input_tokens: 50,
        cache_creation_input_tokens: 0,
      },
    },
  } as unknown as SDKMessage;
}

/** A user message carrying one tool result. */
export function toolResult(
  toolUseId: string,
  content: unknown,
  options: { isError?: boolean; structured?: unknown; parent?: string | null } = {},
): SDKMessage {
  return {
    ...base,
    type: "user",
    parent_tool_use_id: options.parent ?? null,
    message: {
      role: "user",
      content: [
        {
          type: "tool_result",
          tool_use_id: toolUseId,
          content,
          is_error: options.isError ?? false,
        },
      ],
    },
    tool_use_result: options.structured,
  } as unknown as SDKMessage;
}

/** Per-model running totals, as in `modelUsage`. */
export function modelUsage(input: number, output: number, cost: number): ModelUsage {
  return {
    inputTokens: input,
    outputTokens: output,
    cacheReadInputTokens: 0,
    cacheCreationInputTokens: 0,
    webSearchRequests: 0,
    costUSD: cost,
    contextWindow: 200_000,
    maxOutputTokens: 32_000,
  };
}

/** A result message. `total` and `models` are running totals for the call. */
export function result(options: {
  uuids: string[];
  total?: number;
  models?: Record<string, ModelUsage>;
  subtype?: string;
  queued?: number;
  usage?: { input: number; output: number };
  errors?: string[];
}): SDKMessage {
  return {
    ...base,
    type: "result",
    subtype: options.subtype ?? "success",
    duration_ms: 10,
    duration_api_ms: 8,
    is_error: (options.subtype ?? "success") !== "success",
    num_turns: 1,
    result: "done",
    stop_reason: "end_turn",
    total_cost_usd: options.total ?? 0,
    usage: {
      input_tokens: options.usage?.input ?? 0,
      output_tokens: options.usage?.output ?? 0,
      cache_read_input_tokens: 0,
      cache_creation_input_tokens: 0,
    },
    modelUsage: options.models ?? {},
    permission_denials: [],
    errors: options.errors ?? [],
    queued_turn_count: options.queued ?? 0,
    user_message_uuid: options.uuids.at(-1),
    user_message_uuids: options.uuids,
  } as unknown as SDKMessage;
}

/** A rate-limit event. */
export function rateLimitEvent(info: Record<string, unknown>): SDKMessage {
  return { ...base, type: "rate_limit_event", rate_limit_info: info } as unknown as SDKMessage;
}

/** A transcript entry, for fork and rewind. */
export function entry(uuid: string, type: "user" | "assistant", content: unknown): SessionMessage {
  return {
    uuid,
    type,
    session_id: "s",
    message: { content },
    parent_tool_use_id: null,
    parent_agent_id: null,
  };
}
