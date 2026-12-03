// Claude's message stream as items. With `includePartialMessages` the SDK sends `stream_event`
// messages (the API's raw stream: content block start, deltas, stop) before each complete
// `assistant` message, and `user` messages carry tool results. Mapping:
//
// - text blocks: `agent_message` items, streamed with `text` deltas;
// - thinking blocks: `reasoning` items (summarised), streamed the same way;
// - tool_use blocks: `tool_call` items, started when the block starts, updated when the input is
//   complete, completed by the matching `tool_result`;
// - messages from a subagent carry `parent_tool_use_id`, which becomes the items' `parent_id`;
// - `TodoWrite` and the task tools update the plan, shown as one `plan` item per turn;
// - compaction and API retries become `notice` items.
//
// Text and thinking items are named `<message id>:<n>`, n counting those blocks within the API
// message, so the streamed block and the block in the final message get the same id.

import type { SessionEmitter } from "@agentcode/driver-sdk";
import type { DriverItem } from "@agentcode/protocol";
import type {
  SDKAPIRetryMessage,
  SDKAssistantMessage,
  SDKCompactBoundaryMessage,
  SDKPartialAssistantMessage,
  SDKUserMessage,
} from "@anthropic-ai/claude-agent-sdk";
import { fitToolBody } from "./limits.js";
import { PlanTracker } from "./plan.js";
import { toolCallBody as fullCallBody, toolResultBody as fullResultBody } from "./tools.js";

// Every tool call body the mapper sends is fitted to one message.
const toolCallBody: typeof fullCallBody = (name, input) => fitToolBody(fullCallBody(name, input));
const toolResultBody: typeof fullResultBody = (name, input, outcome) =>
  fitToolBody(fullResultBody(name, input, outcome));

type Input = Record<string, unknown>;
type StreamEvent = SDKPartialAssistantMessage["event"];

interface ToolState {
  name: string;
  input: Input | undefined;
  json: string;
  parentId: string | undefined;
  denied: boolean;
}

interface StreamBlock {
  itemId: string;
  kind: "text" | "thinking" | "tool";
}

const TOOL_BLOCKS: readonly string[] = ["tool_use", "server_tool_use", "mcp_tool_use"];

/** Turns SDK messages into item events on the session's emitter. */
export class StreamMapper {
  private readonly tools = new Map<string, ToolState>();
  private readonly currentMessage = new Map<string, string>();
  private readonly blocks = new Map<string, StreamBlock>();
  private readonly streamOrdinal = new Map<string, number>();
  private readonly finalOrdinal = new Map<string, number>();
  private readonly plan = new PlanTracker();
  private planItem: string | undefined;
  private planCount = 0;
  private noticeCount = 0;

  constructor(private readonly events: SessionEmitter) {}

  /** A tool call the person refused: its item ends `cancelled`. */
  denied(toolUseId: string): void {
    const tool = this.tools.get(toolUseId);
    if (tool !== undefined) tool.denied = true;
  }

  /**
   * Makes sure the tool call item for a call Claude asks permission for is in progress and shows
   * `input`, the input that will run, before the request is opened. Starts the item when the
   * stream has not shown it yet. Returns false when the item already ended (nothing to link).
   */
  showCall(toolUseId: string, name: string, input: Input): boolean {
    if (!this.events.alive) return false;
    if (!this.events.seen(toolUseId)) {
      this.startTool(toolUseId, name, input, undefined);
      return this.events.openItem(toolUseId) !== undefined;
    }
    if (this.events.openItem(toolUseId) === undefined) return false;
    const tool = this.tools.get(toolUseId);
    if (tool === undefined) return true;
    if (tool.input === undefined || JSON.stringify(tool.input) !== JSON.stringify(input)) {
      this.setToolInput(toolUseId, input);
    }
    return true;
  }

  /** Completes the turn's plan item, if one is open. Call before the turn ends. */
  endTurn(): void {
    if (this.planItem !== undefined) this.events.completeOpenItem(this.planItem, "completed");
    this.planItem = undefined;
    // Blocks still streaming belong to items the turn's end completes or cancels.
    this.blocks.clear();
  }

  /** A raw stream event. */
  streamEvent(msg: SDKPartialAssistantMessage): void {
    const key = msg.parent_tool_use_id ?? "";
    const parent = this.parentOf(msg.parent_tool_use_id);
    const ev: StreamEvent = msg.event;
    switch (ev.type) {
      case "message_start":
        this.currentMessage.set(key, ev.message.id);
        return;
      case "content_block_start": {
        const messageId = this.currentMessage.get(key);
        if (messageId === undefined) return;
        const block = ev.content_block as { type: string; id?: string; name?: string };
        const blockKey = `${messageId}/${ev.index}`;
        if (block.type === "text" || block.type === "thinking") {
          const itemId = this.nextId(this.streamOrdinal, messageId);
          if (this.events.seen(itemId)) return;
          this.blocks.set(blockKey, { itemId, kind: block.type });
          this.events.itemStarted(
            block.type === "text"
              ? withParent(
                  { id: itemId, status: "in_progress", kind: "agent_message", text: "" },
                  parent,
                )
              : withParent(
                  {
                    id: itemId,
                    status: "in_progress",
                    kind: "reasoning",
                    text: "",
                    summarized: true,
                  },
                  parent,
                ),
          );
        } else if (
          TOOL_BLOCKS.includes(block.type) &&
          block.id !== undefined &&
          block.name !== undefined
        ) {
          this.blocks.set(blockKey, { itemId: block.id, kind: "tool" });
          this.startTool(block.id, block.name, undefined, parent);
        }
        return;
      }
      case "content_block_delta": {
        const messageId = this.currentMessage.get(key);
        const block =
          messageId === undefined ? undefined : this.blocks.get(`${messageId}/${ev.index}`);
        // A block of a turn that already ended (its item was cancelled) streams on: ignore it.
        if (block === undefined || this.events.openItem(block.itemId) === undefined) return;
        const delta = ev.delta as {
          type: string;
          text?: string;
          thinking?: string;
          partial_json?: string;
        };
        if (delta.type === "text_delta" && block.kind === "text") {
          this.events.itemDelta(block.itemId, "text", delta.text ?? "");
        } else if (delta.type === "thinking_delta" && block.kind === "thinking") {
          this.events.itemDelta(block.itemId, "text", delta.thinking ?? "");
        } else if (delta.type === "input_json_delta" && block.kind === "tool") {
          const tool = this.tools.get(block.itemId);
          if (tool !== undefined) tool.json += delta.partial_json ?? "";
        }
        return;
      }
      case "content_block_stop": {
        const messageId = this.currentMessage.get(key);
        const blockKey = `${messageId}/${ev.index}`;
        const block = messageId === undefined ? undefined : this.blocks.get(blockKey);
        if (block === undefined) return;
        this.blocks.delete(blockKey);
        if (block.kind !== "tool") {
          this.events.completeOpenItem(block.itemId, "completed");
          return;
        }
        const tool = this.tools.get(block.itemId);
        if (tool !== undefined && tool.input === undefined && tool.json !== "") {
          const input = parseJson(tool.json);
          if (input !== undefined) this.setToolInput(block.itemId, input);
        }
        return;
      }
      default:
        return;
    }
  }

  /** A complete assistant message: finishes text, starts or updates tool calls. */
  assistant(msg: SDKAssistantMessage): void {
    const parent = this.parentOf(msg.parent_tool_use_id);
    const messageId = msg.message.id;
    for (const raw of msg.message.content) {
      const block = raw as {
        type: string;
        text?: string;
        thinking?: string;
        id?: string;
        name?: string;
        input?: unknown;
      };
      if (block.type === "text" || block.type === "thinking") {
        const itemId = this.nextId(this.finalOrdinal, messageId);
        const text = (block.type === "text" ? block.text : block.thinking) ?? "";
        if (this.events.openItem(itemId) !== undefined) {
          this.events.completeOpenItem(itemId, "completed");
        } else if (!this.events.seen(itemId) && text !== "") {
          this.events.itemCompleted(
            block.type === "text"
              ? withParent({ id: itemId, status: "completed", kind: "agent_message", text }, parent)
              : withParent(
                  { id: itemId, status: "completed", kind: "reasoning", text, summarized: true },
                  parent,
                ),
          );
        }
      } else if (
        TOOL_BLOCKS.includes(block.type) &&
        block.id !== undefined &&
        block.name !== undefined
      ) {
        const input = isObject(block.input) ? block.input : undefined;
        if (!this.tools.has(block.id)) this.startTool(block.id, block.name, input, parent);
        else if (input !== undefined && this.tools.get(block.id)?.input === undefined)
          this.setToolInput(block.id, input);
      }
    }
    if (msg.error === "authentication_failed" || msg.error === "oauth_org_not_allowed") {
      this.notice(
        "error",
        "other",
        "Claude is not signed in. Run `claude` in a terminal and sign in there.",
      );
    }
  }

  /** A user message: tool results complete their tool calls. Prompts and replays are skipped. */
  user(msg: SDKUserMessage): void {
    const content = msg.message.content;
    if (typeof content === "string") return;
    const results = content.filter((b) => b.type === "tool_result");
    for (const block of results) {
      const r = block as { tool_use_id: string; content?: unknown; is_error?: boolean };
      const tool = this.tools.get(r.tool_use_id);
      if (tool === undefined) continue;
      const structured = results.length === 1 ? msg.tool_use_result : undefined;
      const isError = r.is_error === true;
      const body = toolResultBody(tool.name, tool.input, {
        content: r.content,
        isError,
        structured,
      });
      const status = tool.denied ? "cancelled" : isError ? "failed" : "completed";
      this.tools.delete(r.tool_use_id);
      if (tool.name === "TaskCreate" && !isError && this.plan.taskCreated(structured))
        this.planChanged();
      if (this.events.openItem(r.tool_use_id) === undefined && this.events.seen(r.tool_use_id))
        continue;
      this.events.itemCompleted(
        withParent({ id: r.tool_use_id, status, kind: "tool_call", ...body }, tool.parentId),
      );
    }
  }

  /** Older context was summarised. */
  compacted(msg: SDKCompactBoundaryMessage): void {
    const how = msg.compact_metadata.trigger === "manual" ? "on request" : "automatically";
    this.notice("info", "compaction", `Older context was summarised ${how} to make room.`);
  }

  /** A model call is being retried. */
  retrying(msg: SDKAPIRetryMessage): void {
    const code = msg.error === "rate_limit" ? "rate_limit" : "retry";
    this.notice(
      "warning",
      code,
      `Retrying a model call (attempt ${msg.attempt} of ${msg.max_retries}).`,
    );
  }

  private notice(
    level: "info" | "warning" | "error",
    code: "compaction" | "retry" | "rate_limit" | "other",
    text: string,
  ): void {
    this.events.itemCompleted({
      id: `notice-${++this.noticeCount}`,
      status: "completed",
      kind: "notice",
      code,
      level,
      text,
    });
  }

  private startTool(
    id: string,
    name: string,
    input: Input | undefined,
    parent: string | undefined,
  ): void {
    if (this.events.seen(id)) return;
    this.tools.set(id, { name, input, json: "", parentId: parent, denied: false });
    this.events.itemStarted(
      withParent(
        { id, status: "in_progress", kind: "tool_call", ...toolCallBody(name, input) },
        parent,
      ),
    );
    if (input !== undefined) this.inputKnown(name, input);
  }

  private setToolInput(id: string, input: Input): void {
    const tool = this.tools.get(id);
    if (tool === undefined) return;
    tool.input = input;
    if (this.events.openItem(id) !== undefined) {
      this.events.itemUpdated(id, {
        body: { kind: "tool_call", ...toolCallBody(tool.name, input) },
      });
    }
    this.inputKnown(tool.name, input);
  }

  private inputKnown(name: string, input: Input): void {
    if (
      (name === "TodoWrite" && this.plan.todoWrite(input)) ||
      (name === "TaskUpdate" && this.plan.taskUpdate(input))
    ) {
      this.planChanged();
    }
  }

  private planChanged(): void {
    const entries = this.plan.planEntries;
    if (this.planItem !== undefined && this.events.openItem(this.planItem) !== undefined) {
      this.events.itemUpdated(this.planItem, { body: { kind: "plan", entries } });
      return;
    }
    this.planItem = `plan-${++this.planCount}`;
    this.events.itemStarted({ id: this.planItem, status: "in_progress", kind: "plan", entries });
  }

  private parentOf(parentToolUseId: string | null): string | undefined {
    return parentToolUseId !== null && this.events.seen(parentToolUseId)
      ? parentToolUseId
      : undefined;
  }

  private nextId(counters: Map<string, number>, messageId: string): string {
    const n = counters.get(messageId) ?? 0;
    counters.set(messageId, n + 1);
    return `${messageId}:${n}`;
  }
}

function withParent<T extends DriverItem>(item: T, parent: string | undefined): T {
  return parent === undefined ? item : { ...item, parent_id: parent };
}

function isObject(value: unknown): value is Input {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function parseJson(text: string): Input | undefined {
  try {
    const value: unknown = JSON.parse(text);
    return isObject(value) ? value : undefined;
  } catch {
    return undefined;
  }
}
