// Per-turn usage from Claude's result messages.
//
// In streaming input mode each turn ends with a `result` message whose `usage` covers that turn's
// main loop only, while `total_cost_usd` and `modelUsage` are running totals for the whole
// `query()` call, plus any spend restored when it resumed a session (the SDK's cost-tracking
// guide). So the per-turn cost and per-model figures are the difference from the previous result.
// After a resume or fork the restored totals are unknown, so the first turn reports tokens from
// `usage` and leaves cost and per-model figures out. The cost is Claude's own figure and is
// marked `reported`.

import type { Billing, ContextUsage, ModelUsage, TokenUsage, Usage } from "@agentcode/protocol";
import type {
  SDKAssistantMessage,
  SDKResultMessage,
  ModelUsage as SdkModelUsage,
} from "@anthropic-ai/claude-agent-sdk";

interface TurnUsage {
  tokens: TokenUsage;
  models: Map<string, { tokens: TokenUsage; cost: number }>;
  cost: number;
  costKnown: boolean;
  results: number;
  toolCalls: number;
  context: ContextUsage | undefined;
  lastModel: string | undefined;
  lastUsed: number | undefined;
  seen: Set<string>;
}

function emptyTurn(): TurnUsage {
  return {
    tokens: {},
    models: new Map(),
    cost: 0,
    costKnown: true,
    results: 0,
    toolCalls: 0,
    context: undefined,
    lastModel: undefined,
    lastUsed: undefined,
    seen: new Set(),
  };
}

function add(a: TokenUsage, b: TokenUsage): TokenUsage {
  const out: TokenUsage = { ...a };
  for (const key of ["input", "output", "cache_read", "cache_write", "reasoning"] as const) {
    const v = b[key];
    if (v !== undefined) out[key] = (out[key] ?? 0) + v;
  }
  return out;
}

function diffModel(cur: SdkModelUsage, prev: SdkModelUsage | undefined): TokenUsage {
  const d = (a: number, b: number | undefined) => Math.max(0, a - (b ?? 0));
  const tokens: TokenUsage = {
    input: d(cur.inputTokens, prev?.inputTokens),
    output: d(cur.outputTokens, prev?.outputTokens),
    cache_read: d(cur.cacheReadInputTokens, prev?.cacheReadInputTokens),
    cache_write: d(cur.cacheCreationInputTokens, prev?.cacheCreationInputTokens),
  };
  if (cur.thinkingTokens !== undefined) {
    tokens.reasoning = d(cur.thinkingTokens, prev?.thinkingTokens);
  }
  return tokens;
}

function isZero(t: TokenUsage): boolean {
  return Object.values(t).every((v) => v === 0);
}

/** Tracks the running totals of one `query()` call and the current turn's usage. */
export class UsageTracker {
  private baselineKnown: boolean;
  private prevCost = 0;
  private prevModels: Record<string, SdkModelUsage> = {};
  private turn: TurnUsage = emptyTurn();
  private readonly billing: Billing | undefined;

  /** `fresh`: the call started a new session (its totals start at zero). */
  constructor(fresh: boolean, billing?: Billing) {
    this.baselineKnown = fresh;
    this.billing = billing;
  }

  /** A new `query()` call resumed a session: its totals include restored spend. */
  resumed(): void {
    this.baselineKnown = false;
  }

  /** The conversation was reset (`/clear`): the running totals start over. */
  reset(): void {
    this.prevCost = 0;
    this.prevModels = {};
    this.baselineKnown = true;
  }

  /** A new turn starts. */
  startTurn(): void {
    this.turn = emptyTurn();
  }

  /** An assistant message: counts tool calls; the main loop's last request gives context fill. */
  assistant(msg: SDKAssistantMessage): void {
    const message = msg.message;
    for (const block of message.content) if (block.type === "tool_use") this.turn.toolCalls++;
    if (msg.parent_tool_use_id !== null || this.turn.seen.has(message.id)) return;
    this.turn.seen.add(message.id);
    const u = message.usage;
    this.turn.lastModel = message.model;
    this.turn.lastUsed =
      u.input_tokens + (u.cache_read_input_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0);
  }

  /** A result message: adds its share to the turn and moves the baseline. */
  result(r: SDKResultMessage): void {
    const t = this.turn;
    t.results++;
    const total = r.total_cost_usd;
    const usable = this.baselineKnown && total >= this.prevCost;
    if (usable) {
      t.cost += total - this.prevCost;
      let sum: TokenUsage = {};
      for (const [model, cur] of Object.entries(r.modelUsage)) {
        const tokens = diffModel(cur, this.prevModels[model]);
        const cost = Math.max(0, cur.costUSD - (this.prevModels[model]?.costUSD ?? 0));
        if (isZero(tokens) && cost === 0) continue;
        const prev = t.models.get(model);
        t.models.set(model, {
          tokens: prev === undefined ? tokens : add(prev.tokens, tokens),
          cost: (prev?.cost ?? 0) + cost,
        });
        sum = add(sum, tokens);
      }
      t.tokens = add(t.tokens, sum);
    } else {
      t.costKnown = false;
      const u = r.usage;
      t.tokens = add(t.tokens, {
        input: u.input_tokens,
        output: u.output_tokens,
        cache_read: u.cache_read_input_tokens,
        cache_write: u.cache_creation_input_tokens,
      });
    }
    const main = t.lastModel === undefined ? undefined : r.modelUsage[t.lastModel];
    const size = main?.contextWindow ?? Object.values(r.modelUsage)[0]?.contextWindow;
    if (size !== undefined && size > 0 && t.lastUsed !== undefined) {
      t.context = { size, used: t.lastUsed };
    }
    this.prevCost = total;
    this.prevModels = r.modelUsage;
    this.baselineKnown = true;
  }

  /** The current turn's usage so far. */
  current(): Usage {
    const t = this.turn;
    const usage: Usage = { tokens: t.tokens, tool_calls: t.toolCalls };
    if (this.billing !== undefined) usage.billing = this.billing;
    if (t.context !== undefined) usage.context = t.context;
    if (t.costKnown && t.results > 0) {
      usage.cost = { amount: t.cost, currency: "USD", source: "reported" };
      usage.models = [...t.models].map(
        ([model, m]): ModelUsage => ({
          model,
          tokens: m.tokens,
          cost: { amount: m.cost, currency: "USD", source: "reported" },
        }),
      );
    }
    return usage;
  }
}
