// One Claude session: a `query()` in streaming input mode for the life of the session. A turn
// pushes a user message into the input stream; steering pushes another while the turn runs;
// interrupt, model, effort and permission-mode changes go through the `Query` control methods.
// A turn ends at the `result` message that leaves none of its prompts pending.
//
// Claude stamps the first reply to each prompt with the prompt's uuid. Output that answers a
// prompt of a turn that already ended (interrupted, or closed) is dropped rather than shown in
// whatever turn runs next, and requests it makes are refused.

import { randomUUID } from "node:crypto";
import {
  crashed,
  DriverError,
  type DriverSessionHandler,
  invalidState,
  type Logger,
  type SessionEmitter,
} from "@agentcode/driver-sdk";
import type {
  Capabilities,
  ConfigEffect,
  ConfigValue,
  ContentBlock,
  DriverOpenParams,
  Resolution,
  SessionConfig,
} from "@agentcode/protocol";
import type {
  EffortLevel,
  Options,
  SDKMessage,
  SDKResultMessage,
  SDKUserMessage,
  ModelInfo as SdkModelInfo,
  SlashCommand as SdkSlashCommand,
} from "@anthropic-ai/claude-agent-sdk";
import {
  checkConfigValue,
  claudeCapabilities,
  copyConfig,
  fromSdkMode,
  PERMISSION_MODES,
  toSdkMode,
} from "./config.js";
import { forkPoint, rewindPoint, steerId } from "./history.js";
import { toUserMessage } from "./input.js";
import { mcpServers } from "./mcp.js";
import { questionCapabilities, questionOptions } from "./questions.js";
import { AsyncQueue } from "./queue.js";
import { RequestBroker } from "./requests.js";
import { accountState, rateLimitInfo, stopReasonOf } from "./results.js";
import type { ClaudeQuery, ClaudeSdk } from "./sdk.js";
import { allowedSources, type ClaudeSettings } from "./settings.js";
import { StreamMapper } from "./stream.js";
import { openTitle, TitleWatch } from "./title.js";
import { encodeToken } from "./token.js";
import { UsageTracker } from "./usage.js";
import { messageOf, withTimeout } from "./util.js";

/** What a session needs from the driver. */
export interface SessionDeps {
  sdk: ClaudeSdk;
  /** The `claude` program to run. */
  executable: string;
  settings: ClaudeSettings;
  log: Logger;
  /** How long to wait for Claude to start. Default 60 s. */
  startTimeoutMs?: number;
  /** How long after an interrupt to wait for Claude's result before ending the turn. Default 15 s. */
  interruptGraceMs?: number;
  /** New uuids (turn ids, Claude session ids). Default `randomUUID`. */
  newId?: () => string;
  /** Pauses between looks for Claude Code's title (see ./title.ts). */
  titleDelaysMs?: readonly number[];
}

interface Turn {
  id: string;
  /** Prompts sent for this turn (its own and steered ones) that no result has named yet. */
  pending: Set<string>;
  steers: number;
  interrupted: boolean;
  timer: ReturnType<typeof setTimeout> | undefined;
}

type Start = { resume: false } | { resume: true; at?: string };

/** A Claude session. Create it with `ClaudeSession.open`. */
export class ClaudeSession implements DriverSessionHandler {
  private q: ClaudeQuery | undefined;
  private input = new AsyncQueue<SDKUserMessage>();
  private abort = new AbortController();
  private generation = 0;
  private turn: Turn | undefined;
  /** Prompts of ended turns that Claude has not finished answering. */
  private readonly orphans = new Set<string>();
  /** The prompt Claude's output answers, from its stamps. */
  private answering: string | undefined;
  private dead = false;
  private closing = false;
  private models: SdkModelInfo[] = [];
  private commands: SdkSlashCommand[] = [];
  private caps: Capabilities;
  private usage: UsageTracker;
  private readonly mapper: StreamMapper;
  private readonly broker: RequestBroker;
  private readonly newId: () => string;
  /** Passes Claude Code's title on: only for a new session opened without a title. */
  private readonly title: TitleWatch | undefined;

  private constructor(
    private readonly params: DriverOpenParams,
    private readonly events: SessionEmitter,
    private readonly deps: SessionDeps,
    private claudeSessionId: string,
    private config: SessionConfig,
  ) {
    this.newId = deps.newId ?? randomUUID;
    this.mapper = new StreamMapper(events);
    this.broker = new RequestBroker(events, {
      denied: (id) => this.mapper.denied(id),
      showCall: (id, name, input) => this.mapper.showCall(id, name, input),
      refusal: () =>
        this.answeringOrphan() ? "The turn this belongs to has already ended." : undefined,
    });
    this.usage = new UsageTracker(true);
    this.caps = this.capabilities();
    if (params.resume === undefined && openTitle(params.title) === undefined) {
      this.title = new TitleWatch({
        sdk: deps.sdk,
        sessionId: claudeSessionId,
        dir: params.cwd,
        send: (title) => events.sessionTitle(title),
        log: deps.log,
        ...(deps.titleDelaysMs === undefined ? {} : { delaysMs: deps.titleDelaysMs }),
      });
    }
  }

  /** Starts Claude for a new or resumed session and waits until it answers. */
  static async open(
    params: DriverOpenParams,
    events: SessionEmitter,
    deps: SessionDeps,
    claude: { sessionId: string; resume: boolean },
  ): Promise<{ session: ClaudeSession; capabilities: Capabilities; config: SessionConfig }> {
    const config = copyConfig(params.config ?? {});
    // `ask` is the fallback for a mode Claude does not enforce (agents.md section 4).
    if (
      config.permission_mode !== "questions" &&
      !PERMISSION_MODES.includes(config.permission_mode ?? "ask")
    )
      config.permission_mode = "ask";
    config.permission_mode ??= "ask";
    const session = new ClaudeSession(params, events, deps, claude.sessionId, config);
    await session.start(claude.resume ? { resume: true } : { resume: false });
    return { session, capabilities: session.caps, config: copyConfig(session.config) };
  }

  /** The token that reopens this session. */
  get resumeToken(): string {
    return encodeToken(this.claudeSessionId);
  }

  private capabilities(): Capabilities {
    const caps = claudeCapabilities({
      models: this.models,
      commands: this.commands,
      model: this.config.model,
      fileCheckpointing: this.deps.settings.fileCheckpointing,
    });
    return this.config.permission_mode === "questions" ? questionCapabilities(caps) : caps;
  }

  private workspaceOptions(): Options {
    const { settings } = this.deps;
    const options: Options = {
      canUseTool: this.broker.canUseTool,
      permissionMode: toSdkMode(this.config.permission_mode ?? "ask"),
      allowDangerouslySkipPermissions: true,
      systemPrompt:
        this.params.system_prompt === undefined
          ? { type: "preset", preset: "claude_code" }
          : { type: "preset", preset: "claude_code", append: this.params.system_prompt },
      enableFileCheckpointing: settings.fileCheckpointing,
    };
    // Always explicit: Claude's default is every source, the project's included.
    const trusted = this.params.project_trusted === true;
    options.settingSources = allowedSources(settings.settingSources, trusted);
    // `.mcp.json` is not listed under any settings source and a user setting can enable all of
    // a project's servers, so in a project nobody trusted only the servers agentcode passes
    // start (this also leaves out the user's own Claude MCP servers there).
    if (!trusted) options.strictMcpConfig = true;
    const mcp = mcpServers(this.params.mcp_servers ?? []);
    if (Object.keys(mcp).length > 0) options.mcpServers = mcp;
    return options;
  }

  private options(start: Start): Options {
    const options: Options = {
      ...(this.config.permission_mode === "questions"
        ? questionOptions()
        : this.workspaceOptions()),
      cwd: this.params.cwd,
      pathToClaudeCodeExecutable: this.deps.executable,
      includePartialMessages: true,
      abortController: this.abort,
    };
    if (this.config.model !== undefined && this.config.model !== "default")
      options.model = this.config.model;
    if (this.config.effort !== undefined) options.effort = this.config.effort as EffortLevel;
    if (start.resume) {
      options.resume = this.claudeSessionId;
      if (start.at !== undefined) options.resumeSessionAt = start.at;
    } else {
      options.sessionId = this.claudeSessionId;
      // A person named the session: Claude Code need not spend a request naming it.
      const title = openTitle(this.params.title);
      if (title !== undefined) options.title = title;
    }
    return options;
  }

  private async start(start: Start): Promise<void> {
    this.input = new AsyncQueue<SDKUserMessage>();
    this.abort = new AbortController();
    // A new Claude process answers none of the old one's prompts.
    this.orphans.clear();
    this.answering = undefined;
    const generation = ++this.generation;
    const q = this.deps.sdk.query({ prompt: this.input, options: this.options(start) });
    this.q = q;
    void this.consume(q, generation);
    try {
      const init = await withTimeout(q.initializationResult(), this.deps.startTimeoutMs ?? 60_000);
      this.models = init.models;
      this.commands = init.commands;
      this.usage = new UsageTracker(!start.resume, accountState(init.account).billing);
      this.caps = this.capabilities();
    } catch (err) {
      this.stopQuery();
      throw new DriverError("crashed", `Claude did not start: ${messageOf(err)}`);
    }
  }

  private async consume(q: ClaudeQuery, generation: number): Promise<void> {
    try {
      for await (const message of q) {
        if (generation !== this.generation) return;
        this.onMessage(message);
      }
      if (generation === this.generation) this.crash("Claude exited");
    } catch (err) {
      if (generation === this.generation) this.crash(`Claude stopped: ${messageOf(err)}`);
    }
  }

  private crash(message: string): void {
    if (this.dead || this.closing) return;
    this.dead = true;
    this.title?.stop();
    if (this.turn?.timer !== undefined) clearTimeout(this.turn.timer);
    this.turn = undefined;
    this.broker.abandon();
    this.events.fatal(crashed(message));
    this.stopQuery();
  }

  /** True while Claude's output answers a prompt of a turn that already ended. */
  private answeringOrphan(): boolean {
    return this.answering !== undefined && this.orphans.has(this.answering);
  }

  private stamp(m: { parent_tool_use_id: string | null; user_message_uuid?: string }): void {
    if (m.parent_tool_use_id === null && typeof m.user_message_uuid === "string") {
      this.answering = m.user_message_uuid;
    }
  }

  private onMessage(m: SDKMessage): void {
    switch (m.type) {
      case "stream_event":
        this.stamp(m);
        if (!this.answeringOrphan()) this.mapper.streamEvent(m);
        return;
      case "assistant":
        this.stamp(m);
        this.usage.assistant(m);
        if (!this.answeringOrphan()) this.mapper.assistant(m);
        return;
      case "user":
        if (!("isReplay" in m && m.isReplay === true) && !this.answeringOrphan()) {
          this.mapper.user(m);
        }
        return;
      case "result":
        this.onResult(m);
        return;
      case "rate_limit_event":
        this.events.rateLimit(rateLimitInfo(m.rate_limit_info));
        return;
      case "conversation_reset":
        this.usage.reset();
        return;
      case "system":
        if (m.subtype === "compact_boundary") this.mapper.compacted(m);
        else if (m.subtype === "api_retry") this.mapper.retrying(m);
        else if (m.subtype === "status" && m.permissionMode !== undefined)
          this.modeChanged(m.permissionMode);
        return;
      default:
        return;
    }
  }

  private modeChanged(sdkMode: Parameters<typeof fromSdkMode>[0]): void {
    if (this.config.permission_mode === "questions") return;
    const mode = fromSdkMode(sdkMode);
    if (mode === undefined || mode === this.config.permission_mode) return;
    this.config.permission_mode = mode;
    this.events.configChanged(copyConfig(this.config));
  }

  private onResult(r: SDKResultMessage): void {
    this.usage.result(r);
    const named = r.user_message_uuids ?? (r.user_message_uuid ? [r.user_message_uuid] : undefined);
    for (const id of named ?? []) this.orphans.delete(id);
    this.answering = undefined;
    const turn = this.turn;
    if (turn === undefined) return;
    for (const id of named ?? []) turn.pending.delete(id);
    // A prompt of this turn that no result has named yet is still to be answered, whether or
    // not Claude had read it when this result was made: its output belongs to this turn. (A
    // result that names no prompt comes from an older Claude: trust its queue count.)
    const waiting =
      turn.pending.size > 0 && (named !== undefined || (r.queued_turn_count ?? 0) > 0);
    if (!turn.interrupted && waiting) {
      this.events.usage(this.usage.current());
      return;
    }
    const { stop, error } = stopReasonOf(r, turn.interrupted);
    this.endTurn(stop, error);
  }

  private endTurn(stop: Parameters<SessionEmitter["completeTurn"]>[0], error?: string): void {
    const turn = this.turn;
    if (turn === undefined) return;
    if (turn.timer !== undefined) clearTimeout(turn.timer);
    this.turn = undefined;
    for (const id of turn.pending) this.orphans.add(id);
    // Requests Claude still waits on (opened after an interrupt) are withdrawn and answered, so
    // its `canUseTool` callback does not hang past the turn.
    this.broker.withdrawAll();
    this.mapper.endTurn();
    const options: { usage: ReturnType<UsageTracker["current"]>; error?: string } = {
      usage: this.usage.current(),
    };
    if (error !== undefined) options.error = error;
    this.events.completeTurn(stop, options);
    this.title?.turnEnded();
  }

  private alive(): void {
    if (this.dead) throw crashed("Claude is no longer running");
    if (this.closing) throw invalidState("the session is closed");
  }

  async startTurn(input: ContentBlock[]): Promise<void> {
    this.alive();
    if (this.turn !== undefined) throw invalidState("a turn is running");
    const id = this.newId();
    const message = toUserMessage(input, id);
    this.turn = { id, pending: new Set([id]), steers: 0, interrupted: false, timer: undefined };
    this.usage.startTurn();
    this.events.startTurn(id);
    this.input.push(message);
  }

  async steer(input: ContentBlock[]): Promise<void> {
    this.alive();
    const turn = this.turn;
    if (turn === undefined) throw invalidState("no turn is running");
    // Derived from the turn's id, so a fork at this turn keeps it (see ./history.ts).
    const id = steerId(turn.id, turn.steers + 1);
    const message = toUserMessage(input, id);
    turn.steers++;
    turn.pending.add(id);
    this.input.push(message);
  }

  async interrupt(): Promise<void> {
    const turn = this.turn;
    if (turn === undefined || this.dead || turn.interrupted) return;
    turn.interrupted = true;
    this.broker.withdrawAll();
    turn.timer = setTimeout(() => {
      if (this.turn === turn) this.endTurn("interrupted");
    }, this.deps.interruptGraceMs ?? 15_000);
    turn.timer.unref?.();
    try {
      await this.q?.interrupt();
    } catch (err) {
      this.deps.log(`interrupt failed: ${messageOf(err)}`);
    }
  }

  async resolveRequest(requestId: string, resolution: Resolution): Promise<void> {
    this.broker.resolve(requestId, resolution);
  }

  async setConfig(key: string, value: ConfigValue): Promise<ConfigEffect> {
    this.alive();
    const q = this.q;
    if (q === undefined) throw crashed("Claude is not running");
    const v = checkConfigValue(this.caps.config, key, value);
    try {
      if (key === "model") {
        await q.setModel(v === "default" ? undefined : v);
        this.config.model = v;
        const before = JSON.stringify(this.caps.config);
        const efforts = this.capabilities().config.find((o) => o.key === "effort")?.choices ?? [];
        if (
          this.config.effort !== undefined &&
          !efforts.some((c) => c.value === this.config.effort)
        ) {
          delete this.config.effort;
        }
        this.caps = this.capabilities();
        if (JSON.stringify(this.caps.config) !== before) {
          this.events.setCapabilities(this.caps);
          this.events.configChanged(copyConfig(this.config), this.caps);
        }
      } else if (key === "effort") {
        await q.applyFlagSettings({ effortLevel: v as EffortLevel });
        this.config.effort = v;
      } else {
        const answer = await q.setPermissionMode(toSdkMode(v));
        const actual = fromSdkMode(answer?.mode) ?? v;
        this.config.permission_mode = actual;
        if (actual !== v) this.events.configChanged(copyConfig(this.config));
      }
    } catch (err) {
      if (err instanceof DriverError) throw err;
      throw new DriverError("agent", `Claude refused the change: ${messageOf(err)}`);
    }
    return "immediate";
  }

  async fork(at: string | undefined): Promise<string> {
    this.alive();
    if (this.turn !== undefined) throw invalidState("a turn is running");
    const upTo = await forkPoint(this.deps.sdk, this.claudeSessionId, this.params.cwd, at);
    const options: { dir: string; upToMessageId?: string } = { dir: this.params.cwd };
    if (upTo !== undefined) options.upToMessageId = upTo;
    const fork = await this.deps.sdk.forkSession(this.claudeSessionId, options);
    return encodeToken(fork.sessionId);
  }

  async rewind(to: string): Promise<void> {
    this.alive();
    if (this.turn !== undefined) throw invalidState("a turn is running");
    const at = await rewindPoint(this.deps.sdk, this.claudeSessionId, this.params.cwd, to);
    if (this.deps.settings.fileCheckpointing) {
      const files = await this.q?.rewindFiles(to);
      if (files !== undefined && !files.canRewind) {
        throw new DriverError(
          "agent",
          `Claude cannot rewind the files: ${files.error ?? "no checkpoint"}`,
        );
      }
    }
    this.generation++;
    this.stopQuery();
    try {
      await this.start({ resume: true, at });
    } catch (err) {
      this.crash(messageOf(err));
      throw err;
    }
  }

  async close(): Promise<void> {
    if (this.closing) return;
    // First, so the turn ended below starts no look for a title.
    this.title?.stop();
    if (this.turn !== undefined && !this.dead) {
      this.broker.withdrawAll();
      this.endTurn("interrupted");
    }
    this.closing = true;
    this.events.close();
    this.stopQuery();
  }

  private stopQuery(): void {
    this.input.close();
    try {
      this.q?.close();
    } catch (err) {
      this.deps.log(`closing Claude failed: ${messageOf(err)}`);
    }
    this.abort.abort();
  }
}
