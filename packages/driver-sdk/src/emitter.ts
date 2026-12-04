// The session helper: the only way a driver sends events for a session. It keeps the event
// sequence valid by construction (see the ordering rules in crates/ac-driver-api/src/driver.rs):
// it tracks the running turn, open items and open requests, completes or cancels stragglers
// when a turn ends, refuses a final status in an update, and drops everything after `fatal` or
// `close`. Misuse throws `SequenceError`, because it is a bug in the driver.

import type {
  Capabilities,
  DeltaChannel,
  DriverError as DriverErrorWire,
  DriverEvent,
  DriverItem,
  DriverRequest,
  ItemPatch,
  ItemStatus,
  RateLimitInfo,
  ResumeToken,
  SessionConfig,
  StopReason,
  Usage,
} from "@agentcode/protocol";
import { MAX_MESSAGE_BYTES } from "@agentcode/protocol";
import { DriverError, SequenceError } from "./errors.js";
import { jsonBytes } from "./fit.js";
import { applyDelta, applyDriverPatch, deltaFits, isFinalStatus, withStatus } from "./items.js";

/**
 * The largest request or item an event may carry: the message limit less room for the
 * `driver/event` envelope. A larger event would be dropped on the wire, so `requestOpened`
 * refuses it (fit the text first; see `shortenText` and `fitJson`).
 */
export const MAX_EVENT_PAYLOAD_BYTES = MAX_MESSAGE_BYTES - 64 * 1024;

/** Receives each event, in order. */
export type EventSink = (event: DriverEvent) => void;

interface OpenItem {
  item: DriverItem;
  turn: string | undefined;
}

/** Options for `SessionEmitter.completeTurn`. */
export interface CompleteTurnOptions {
  /** Final per-turn usage. */
  usage?: Usage;
  /** What went wrong, for stop reason `error`. */
  error?: string;
  /**
   * Status for items still in progress. Default: `completed` for `end_turn`, `cancelled`
   * otherwise.
   */
  stragglers?: ItemStatus;
}

/** Emits the events of one driver session. */
export class SessionEmitter {
  private readonly sink: EventSink;
  private capabilities: Capabilities | undefined;
  private held: DriverEvent[] | undefined = [];
  private readySent = false;
  private ended = false;
  private turn: string | undefined;
  private readonly turnIds = new Set<string>();
  private readonly items = new Map<string, OpenItem>();
  private readonly seenItems = new Set<string>();
  private readonly requests = new Map<string, DriverRequest>();
  private readonly seenRequests = new Set<string>();
  private titled = false;

  /**
   * `sink` receives the events. Until `activate` is called they are held back (the dispatcher
   * activates the emitter once `open` succeeded).
   */
  constructor(sink: EventSink, capabilities?: Capabilities) {
    this.sink = sink;
    this.capabilities = capabilities;
  }

  /** The running turn's id, or `undefined`. */
  get turnId(): string | undefined {
    return this.turn;
  }

  /** False after `fatal` or `close`: further events are dropped. */
  get alive(): boolean {
    return !this.ended;
  }

  /** True once an item with this id was started or completed. */
  seen(itemId: string): boolean {
    return this.seenItems.has(itemId);
  }

  /** The item as last sent, while it is in progress. */
  openItem(itemId: string): DriverItem | undefined {
    return this.items.get(itemId)?.item;
  }

  /** True while the request is open (opened, not resolved, not withdrawn). */
  isRequestOpen(requestId: string): boolean {
    return this.requests.has(requestId);
  }

  /** The open requests. */
  openRequests(): DriverRequest[] {
    return [...this.requests.values()];
  }

  /** Sets the capabilities the helper checks events against. */
  setCapabilities(capabilities: Capabilities): void {
    this.capabilities = capabilities;
  }

  /** The session is open. Sent at most once, and first. */
  ready(config: SessionConfig, resumeToken?: ResumeToken, capabilities?: Capabilities): void {
    if (this.readySent) throw new SequenceError("`ready` was already sent");
    const event: DriverEvent = { type: "ready", config };
    if (resumeToken !== undefined) event.resume_token = resumeToken;
    if (capabilities !== undefined) {
      event.capabilities = capabilities;
      this.capabilities = capabilities;
    }
    this.readySent = true;
    if (this.held !== undefined) this.held.unshift(event);
    else this.sink(event);
  }

  /** True once `ready` was emitted (or queued). */
  get isReady(): boolean {
    return this.readySent;
  }

  /**
   * Sends the held events. `fallback` builds `ready` when the driver has not sent one. Called by
   * the dispatcher after `open` succeeded.
   */
  activate(fallback: () => { config: SessionConfig; resumeToken?: ResumeToken }): void {
    if (!this.readySent) {
      const r = fallback();
      this.ready(r.config, r.resumeToken);
    }
    const held = this.held ?? [];
    this.held = undefined;
    for (const event of held) this.sink(event);
  }

  /** Drops the held events and ends the emitter. Called when `open` failed. */
  discard(): void {
    this.held = [];
    this.ended = true;
  }

  /** Starts a turn. Items still open from outside a turn are completed first. */
  startTurn(turnId: string): void {
    if (this.turn !== undefined) throw new SequenceError(`turn ${this.turn} is still running`);
    if (this.turnIds.has(turnId)) throw new SequenceError(`turn id ${turnId} was used before`);
    for (const [id, open] of this.items) {
      if (open.turn === undefined) this.finish(id, "completed");
    }
    this.turnIds.add(turnId);
    this.turn = turnId;
    this.send({ type: "turn_started", turn_id: turnId });
  }

  /** Starts an item. A final status completes it at once. */
  itemStarted(item: DriverItem): void {
    this.checkNewItem(item);
    if (isFinalStatus(item.status)) {
      this.seenItems.add(item.id);
      this.send({ type: "item_completed", item });
      return;
    }
    this.seenItems.add(item.id);
    this.items.set(item.id, { item, turn: this.turn });
    this.send({ type: "item_started", item });
  }

  /** Appends streaming text (`text`) or command output (`output`) to an item in progress. */
  itemDelta(itemId: string, channel: DeltaChannel, text: string): void {
    const open = this.requireOpen(itemId, "a delta");
    if (!deltaFits(open.item, channel)) {
      throw new SequenceError(`channel ${channel} does not fit ${open.item.kind} item ${itemId}`);
    }
    if (text === "") return;
    open.item = applyDelta(open.item, channel, text);
    this.send({ type: "item_delta", item_id: itemId, channel, text });
  }

  /** Updates an item in progress. A final status is refused: use `itemCompleted`. */
  itemUpdated(itemId: string, patch: ItemPatch): void {
    const open = this.requireOpen(itemId, "an update");
    if (patch.status !== undefined && isFinalStatus(patch.status)) {
      throw new SequenceError(`final status ${patch.status} in an update; complete the item`);
    }
    const next = applyDriverPatch(open.item, patch);
    if (next === undefined) throw new SequenceError(`patch kind does not match item ${itemId}`);
    open.item = next;
    this.send({ type: "item_updated", item_id: itemId, patch });
  }

  /**
   * Completes an item with its full, final content. A status that is not final is read as
   * `completed`. An item never started is started and completed at once.
   */
  itemCompleted(item: DriverItem): void {
    const final = isFinalStatus(item.status) ? item : withStatus(item, "completed");
    if (this.items.has(item.id)) {
      this.items.delete(item.id);
      this.send({ type: "item_completed", item: final });
      return;
    }
    this.checkNewItem(item);
    this.seenItems.add(item.id);
    this.send({ type: "item_completed", item: final });
  }

  /**
   * Completes an item in progress with what was last sent plus every delta since, optionally
   * with a new status. Returns false when the item is not in progress.
   */
  completeOpenItem(itemId: string, status: ItemStatus = "completed"): boolean {
    if (!this.items.has(itemId)) return false;
    this.finish(itemId, status);
    return true;
  }

  /** Opens a permission or question request. */
  requestOpened(request: DriverRequest): void {
    if (this.seenRequests.has(request.id)) {
      throw new SequenceError(`request id ${request.id} was used before`);
    }
    if (request.kind === "question" && this.capabilities?.questions === false) {
      throw new SequenceError("question request without the `questions` capability");
    }
    if (jsonBytes(request) > MAX_EVENT_PAYLOAD_BYTES) {
      // Sent, it would be dropped and the agent would wait for an answer that never comes.
      throw new SequenceError(`request ${request.id} is larger than the message size limit`);
    }
    this.seenRequests.add(request.id);
    this.requests.set(request.id, request);
    this.send({ type: "request_opened", request });
  }

  /** Marks a request answered (no event: the host knows). Returns false when it was not open. */
  requestResolved(requestId: string): boolean {
    return this.requests.delete(requestId);
  }

  /** The agent stopped waiting on an open request. Returns false when it was not open. */
  requestWithdrawn(requestId: string): boolean {
    if (!this.requests.delete(requestId)) return false;
    this.send({ type: "request_withdrawn", request_id: requestId });
    return true;
  }

  /** Running usage totals for the current turn. `duration_ms` and `changes` are left out. */
  usage(usage: Usage): void {
    this.send({ type: "usage", usage: stripServerFields(usage) });
  }

  /** Rate-limit state. Needs the `rate_limits` capability. */
  rateLimit(info: RateLimitInfo): void {
    if (this.capabilities?.rate_limits === false) {
      throw new SequenceError("rate_limit without the `rate_limits` capability");
    }
    this.send({ type: "rate_limit", info });
  }

  /** The harness changed configuration by itself, or the options changed. */
  configChanged(config: SessionConfig, capabilities?: Capabilities): void {
    const event: DriverEvent = { type: "config_changed", config };
    if (capabilities !== undefined) {
      event.capabilities = capabilities;
      this.capabilities = capabilities;
    }
    this.send(event);
  }

  /** True once the session was named (`sessionTitle`). */
  get isTitled(): boolean {
    return this.titled;
  }

  /**
   * The agent named the session: sends `session_title`. `usage` is what making the title cost
   * when the driver made a model call of its own for it; leave it out when it cost nothing extra
   * (the harness named the session itself). The server-measured `duration_ms` and `changes`
   * are stripped. Mirrors the Rust `EventEmitter::session_title`: an empty title (after
   * trimming) or a second title for the session throws `SequenceError`. When to name a session
   * (the first turn of a new session, never a resumed one, not when `OpenParams.title` is
   * present) is the driver's to decide. Dropped after `fatal` or `close`.
   */
  sessionTitle(title: string, usage?: Usage): void {
    if (this.ended) return;
    if (title.trim() === "") {
      throw new SequenceError("`session_title` needs a title that is not empty");
    }
    if (this.titled) throw new SequenceError("the session was already named");
    const event: DriverEvent = { type: "session_title", title };
    if (usage !== undefined) event.usage = stripServerFields(usage);
    this.titled = true;
    this.send(event);
  }

  /**
   * Ends the running turn: withdraws open requests, completes or cancels items still in
   * progress, then sends `turn_completed`. Returns false when no turn is running.
   */
  completeTurn(stopReason: StopReason, options: CompleteTurnOptions = {}): boolean {
    const turnId = this.turn;
    if (turnId === undefined || this.ended) return false;
    for (const id of [...this.requests.keys()]) this.requestWithdrawn(id);
    const status = options.stragglers ?? (stopReason === "end_turn" ? "completed" : "cancelled");
    for (const id of [...this.items.keys()]) this.finish(id, status);
    this.turn = undefined;
    const event: DriverEvent = { type: "turn_completed", turn_id: turnId, stop_reason: stopReason };
    if (options.usage !== undefined) event.usage = stripServerFields(options.usage);
    if (options.error !== undefined) event.error = options.error;
    this.send(event);
    return true;
  }

  /** The session cannot continue. Nothing is sent afterwards. */
  fatal(error: DriverError | DriverErrorWire): void {
    if (this.ended) return;
    const wire = error instanceof DriverError ? error.toWire() : error;
    this.send({ type: "fatal", error: wire });
    this.ended = true;
    this.turn = undefined;
    this.items.clear();
    this.requests.clear();
  }

  /** The session is closed: nothing more is sent. */
  close(): void {
    this.ended = true;
  }

  private finish(itemId: string, status: ItemStatus): void {
    const open = this.items.get(itemId);
    if (open === undefined) return;
    this.items.delete(itemId);
    this.send({ type: "item_completed", item: withStatus(open.item, status) });
  }

  private requireOpen(itemId: string, what: string): OpenItem {
    const open = this.items.get(itemId);
    if (open === undefined) throw new SequenceError(`${what} for item ${itemId}, not in progress`);
    return open;
  }

  private checkNewItem(item: DriverItem): void {
    if (this.seenItems.has(item.id)) throw new SequenceError(`item id ${item.id} was used before`);
    if (item.kind === "user_message") throw new SequenceError("drivers never emit user_message");
    if (item.parent_id !== undefined && !this.seenItems.has(item.parent_id)) {
      throw new SequenceError(`parent ${item.parent_id} of item ${item.id} was never sent`);
    }
    const caps = this.capabilities;
    if (caps === undefined) return;
    if (item.kind === "plan" && !caps.plan) throw new SequenceError("plan item without `plan`");
    if (item.kind === "reasoning" && caps.reasoning === "none") {
      throw new SequenceError("reasoning item with `reasoning: none`");
    }
    if (item.kind === "tool_call" && item.tool.kind === "subagent" && !caps.subagents) {
      throw new SequenceError("subagent tool call without `subagents`");
    }
  }

  private send(event: DriverEvent): void {
    if (this.ended) return;
    if (this.held !== undefined) this.held.push(event);
    else this.sink(event);
  }
}

function stripServerFields(usage: Usage): Usage {
  const { duration_ms: _d, changes: _c, ...rest } = usage;
  return rest;
}
