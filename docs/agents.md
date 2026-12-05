# agentcode: drivers, agents, and the native loop

Status: agreed 2026-11-29.

## 1. Two words

A **driver** is code that knows how to run one kind of agent harness. There
are four built in.

An **agent** is what a person picks when starting a session: a driver plus
settings. `claude` and `codex` are built-in agents. `reviewer.md` in your
config directory is an agent you wrote.

Sessions are routed by agent id, not by driver. Two agents can share a driver,
for example two Claude agents using different API keys.

Without any configuration, two agents exist: `claude` and `codex`. A `native`
agent appears once a model provider and a default model are configured:

```toml
# ~/.config/agentcode/config.toml
[providers.anthropic]
kind = "anthropic"
api_key = { env = "ANTHROPIC_API_KEY" }

[drivers.native]
model = "anthropic/claude-opus-5-5"
```

ACP agents and out-of-process drivers have no default agent; each exists only
when a config table or an agent file defines it.

## 2. The driver interface

Defined in `crates/ac-driver-api`. Sketch:

```rust
#[async_trait]
pub trait Driver: Send + Sync {
    /// Static facts: id, display name.
    fn descriptor(&self) -> DriverDescriptor;

    /// Is the harness installed, which version, is it authenticated,
    /// which models and options does it offer.
    async fn probe(&self, agent: &AgentConfig) -> ProbeReport;

    /// Open a new session or resume one from a token the driver issued earlier.
    async fn open(
        &self,
        params: OpenParams,            // agent config, workspace path, resume token, MCP servers,
                                       // project trust, the session's title when it has one
        host: Arc<dyn DriverHost>,     // services the server offers the driver
        events: mpsc::Sender<DriverEvent>,
    ) -> Result<Box<dyn DriverSession>, DriverError>;
}

#[async_trait]
pub trait DriverSession: Send {
    fn capabilities(&self) -> &Capabilities;

    async fn start_turn(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError>;
    async fn interrupt(&mut self) -> Result<(), DriverError>;
    async fn resolve_request(&mut self, id: DriverRequestId, r: Resolution) -> Result<(), DriverError>;
    async fn set_config(&mut self, key: &str, value: ConfigValue) -> Result<ConfigEffect, DriverError>;
    async fn close(self: Box<Self>) -> Result<(), DriverError>;

    // Optional; default implementations return DriverError::Unsupported.
    async fn steer(&mut self, input: Vec<ContentBlock>) -> Result<(), DriverError>;
    async fn fork(&mut self, at: Option<DriverTurnId>) -> Result<ResumeToken, DriverError>;
    async fn rewind(&mut self, to: DriverTurnId) -> Result<(), DriverError>;
}
```

`ConfigEffect` says when a change applies: `immediate`, `next_turn`, or
`restart_required`. The server acts on that instead of knowing which driver
it is talking to.

### Rules that keep the interface small

T3 Code's adapter interface grew about fifteen optional methods, mostly for
edge cases. To avoid that:

1. A new behaviour is first an event or a capability, and only then a method.
2. The three optional methods above are the complete list for version 1.
3. Nothing outside a driver's crate may branch on a driver or agent name. CI
   greps for it.
4. A capability the driver does not declare is not faked. In particular a
   permission mode is never simulated by auto-answering approvals.

## 3. Driver events

Drivers emit `DriverEvent`s. The session actor assigns ids and sequence
numbers, stores what is durable, and publishes the client events described in
[protocol.md](protocol.md). The item, request and usage shapes are the same
types as on the wire, with driver-local ids.

On the wire the event tag is `type` in snake_case (`ready`, `turn_started`,
`item_delta` and so on).

| Event | Meaning |
|-------|---------|
| `Ready { resume_token, config, capabilities? }` | Session is open. The token reopens it later. |
| `TurnStarted { turn_id }` | |
| `ItemStarted { item }` | |
| `ItemDelta { item_id, channel, text }` | Streaming text or command output. |
| `ItemUpdated { item_id, patch }` | For example a tool call gaining a title or a plan entry changing status. |
| `ItemCompleted { item }` | Final content. |
| `RequestOpened { request }` | Permission or question. |
| `RequestWithdrawn { request_id }` | The agent stopped waiting, for example after an interrupt. The server marks the request `expired`. |
| `Usage { usage }` | Running totals for the turn. |
| `RateLimit { info }` | Needs the `rate_limits` capability. |
| `ConfigChanged { config, capabilities? }` | The harness changed model or mode by itself, or its options changed (for example effort choices that depend on the model). |
| `SessionTitle { title, usage? }` | The agent named the session. `usage` is what making the title cost when the driver made a model call of its own for it; absent when it cost nothing extra. It may name the model that made the title in one `models` entry, whatever the `usage` capability. |
| `TurnCompleted { turn_id, stop_reason, usage }` | |
| `Fatal { error }` | The driver process died or cannot continue. |

What every driver must hold to:

- A turn starts only when the server calls `start_turn`. A driver never starts
  one by itself.
- A driver never emits `user_message` items. The server records one for each
  `turn/start` and each `turn/steer`.
- The server passes the user's content blocks through unchanged. The driver
  turns `file`, `selection` and `diagnostics` blocks into what its harness
  takes; `ac-driver-api` has a default rendering so drivers agree. A `file`
  block is a reference the agent reads, not content to paste.
- Usage is always per turn. A driver whose harness reports only running
  session totals subtracts.
- In an `ItemUpdated` patch, leave fields that are fed by deltas empty (message
  text, terminal output) unless you mean to replace them; the server keeps
  what has accumulated.
- An item emitted when no turn is running is attached to the most recent turn
  that has not been rewound; with none, the server holds it until the next
  turn starts.
- In a patch, `content` always replaces the whole list, so a driver resends
  every block it wants kept.
- A driver names a session (`SessionTitle`) at most once, for the first turn
  of a new session, never for a resumed one, and not at all when
  `OpenParams.title` is present: that field carries the session's title when
  it was opened with one. The title is not empty. The server uses it only
  while the session has no title or the provisional one it took from the
  first prompt, never over a title a person set, and records `usage`, when
  present, as a usage row with purpose `title`, under the model the usage
  names (the session's model when it names none). `EventEmitter::session_title`
  refuses an empty or second title; the mock driver's `session_title` script
  step sends one. A driver that makes a request of its own for the title
  runs it beside the first turn, never delays or fails the turn for it,
  gives up after a time limit, stops it when the session closes, and
  honours two agent settings: `titles = false` turns the request off and
  `title_model` names its model. Every such request uses the same
  instructions: "Write a short title, at most six words, for a coding
  session that starts with the message below. Answer with the title only:
  no quotes, no final full stop.", and sends only the text the person typed
  in the first prompt, cut to 2,000 characters.

## 4. Capabilities

```rust
pub struct Capabilities {
    pub resume: bool,                 // reopen after a server or driver restart
    pub steer: bool,                  // add input to a running turn
    pub fork: bool,
    pub rewind: Rewind,               // None | Conversation | ConversationAndFiles
    pub images: bool,
    pub reasoning: Reasoning,         // None | Summary | Full
    pub plan: bool,
    pub questions: bool,              // structured questions to the user
    pub subagents: bool,
    pub usage: UsageDetail,           // None | ContextOnly | PerTurn | PerModel
    pub cost: CostDetail,             // None | Cumulative | PerTurn
    pub rate_limits: bool,
    pub mcp_passthrough: bool,        // accepts MCP server definitions from us
    pub system_prompt: SystemPrompt,  // None | Append | Replace
    pub permission_modes: Vec<PermissionMode>,
    pub config: Vec<ConfigOption>,    // model, effort and driver-specific options with allowed values
    pub commands: Vec<CommandInfo>,   // slash commands the agent accepts in prompt text
}
```

Clients read these from the session and hide what is not supported. A
session's `capabilities.config` is the authority on what can be set right now;
the model list on an agent is only what a probe saw before any session
existed.

### Permission modes

One vocabulary across drivers. A driver lists the modes it enforces natively.

| Mode | Meaning |
|------|---------|
| `ask` | Ask before edits and commands. The fallback when a requested mode is unsupported. |
| `accept_edits` | File edits are allowed; commands still ask. |
| `plan` | Read-only. The agent proposes and does not change anything. |
| `auto` | The harness decides using its own sandbox or classifier. |
| `full_access` | No prompts. Shown with a warning. |

## 5. The built-in drivers

Facts about the three external surfaces below were checked against their
published documentation on 2026-11-29. They change quickly; each driver crate
pins the version it was written against and says so in its README.

### 5.1 Codex (`ac-driver-codex`, Rust)

Spawns `codex app-server` and speaks its JSON-RPC over stdio (line-delimited,
no `jsonrpc` field). Types are generated from the schema that
`codex app-server generate-json-schema` emits, vendored at a pinned version,
with unknown fields and variants tolerated.

| Ours | Codex app-server |
|------|------------------|
| open / resume | `initialize`, `thread/start`, `thread/resume` |
| start turn | `turn/start` with per-turn `model`, `effort`, sandbox policy |
| steer | `turn/steer` |
| interrupt | `turn/interrupt` |
| fork | `thread/fork` |
| rewind | `thread/revert` |
| items | `item/started`, `item/completed`, `item/*/delta`, `turn/plan/updated`, `turn/diff/updated` |
| requests | `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`, `item/permissions/requestApproval`, `item/tool/requestUserInput`, `mcpServer/elicitation/request` |
| usage | `thread/tokenUsage/updated`; cost is estimated from the model catalog |
| rate limits | `account/rateLimits/updated` |
| models | `model/list` with supported reasoning efforts; the default model and effort are the ones Codex is configured with (`config/read`: `model`, `model_reasoning_effort`), which a thread started with no model runs on, and the catalog's `isDefault` only when the configuration names none |
| session title | `thread/name/updated` when Codex names the thread; otherwise a request of the driver's own (below) |

Authentication is Codex's own: an existing `codex login` (ChatGPT sign-in or
API key) under `CODEX_HOME`. `probe` reports the account state through
`account/*`. ChatGPT sign-in sets `billing: subscription`.

Session titles. A new session opened without a title is named once. When
Codex names the session's thread (`thread/name/updated`), that name is used,
at no extra cost. Otherwise the driver asks for a title beside the first
turn: one extra request per new session, on the Codex account, in a separate
thread on the same app-server, started with `ephemeral: true` (not saved in
the Codex history), a read-only sandbox and approval policy `never`,
constrained by an `outputSchema` to `{"title": string}`. Nothing of that
thread reaches the session: its notifications are routed away by thread id
and its requests are declined. Its token usage travels with the title,
naming the model that made it. It gives up after 30 seconds. The model is
`title_model` when set; otherwise the cheapest model the account lists
(`model/list`) by the catalog's list prices, or the session's model when
none has a price; always at the model's lowest reasoning effort. With
`titles = false` no request is made; a name Codex gives is still used.

### 5.2 Claude (`ac-driver-ext` host + `drivers/claude` bridge, TypeScript)

The Claude Agent SDK exists for TypeScript and Python. The bridge is a small
Node program that uses `@anthropic-ai/claude-agent-sdk` and speaks the stdio
driver protocol (section 6) to the server. Node 18 or newer is needed only
when the Claude agent is used; `agentcode doctor` checks for it.

| Ours | Claude Agent SDK |
|------|------------------|
| open / resume | `query()` in streaming-input mode; `resume` option |
| start turn, steer | push an `SDKUserMessage` into the input stream |
| interrupt | `Query.interrupt()` |
| fork | `forkSession` |
| rewind | `rewindFiles()` with `enableFileCheckpointing`; `resumeSessionAt` |
| items | `assistant` and `user` messages, `stream_event` deltas with `includePartialMessages`, `parent_tool_use_id` for subagents |
| requests | `canUseTool` for permissions; the built-in `AskUserQuestion` tool for questions |
| set model, mode | `Query.setModel()`, `Query.setPermissionMode()` |
| usage and cost | `usage`, `modelUsage`, `total_cost_usd` on the `result` message (the SDK documents the cost as an estimate) |
| rate limits | `SDKRateLimitEvent` |
| MCP, subagents, prompt | `mcpServers`, `agents`, `systemPrompt` preset with `append` |
| session title | the `title` option for a session opened with one (no `session_title` then); otherwise the session's title in Claude Code (`customTitle` from `getSessionInfo`, which the SDK fills with a custom title or else Claude Code's generated title, so a rename made in Claude Code counts too; `summary` is not used: before a title exists it is the last prompt), looked for after the first turn's result, a few more times over the next seconds and once after the second turn, and sent once as `session_title` without `usage`. The bridge makes no request of its own for a title |

Authentication follows the rules in [architecture.md](architecture.md),
section 11, O1. In practice:

- The bridge points the SDK at the Claude Code the user installed
  (`pathToClaudeCodeExecutable`: `claude` on `PATH`, or the path in the agent's
  config). agentcode does not ship or modify the binary. If none is found,
  `probe` reports "not installed" with a pointer to Anthropic's install page.
- The bridge passes its environment through untouched and sets nothing that
  limits how Claude Code authenticates. Whatever that install is signed in
  with is used: a Claude account, `ANTHROPIC_API_KEY`, or Bedrock, Vertex or
  Foundry through Claude Code's own environment switches.
- There is no Claude login in agentcode. `probe` reports signed in or not, and
  when not, tells the user to run `claude` and sign in there.
- The bridge and server never open, copy or log Claude Code's credential
  files or tokens, and no config key accepts one.
- A second Claude agent with a different `CLAUDE_CONFIG_DIR` is allowed for
  keeping work and personal accounts apart. Nothing rotates between accounts.
- The agent is shown as "Claude". Nothing is called "Claude Code".

### 5.3 ACP (`ac-driver-acp`, Rust)

Runs any agent that speaks the Agent Client Protocol over stdio, using the
`agent-client-protocol` crate. The server is the ACP client. It implements
`fs/*` and `terminal/*` against the session workspace and turns
`session/request_permission` and `elicitation/create` into requests.

Targets ACP v1, the stable version. ACP v2 is in preview and is added behind
version negotiation once it settles.

Capabilities are derived from what the agent advertises at `initialize`.
Standard ACP reports context fill and cumulative cost through `usage_update`
but not per-turn token counts, so most ACP agents show `usage: ContextOnly`.
An agent may send per-turn tokens in `_meta.agentcode.usage`; the field is
documented in the driver crate so agent authors can opt in.

When the agent sends `session_info_update` with a title, the driver passes
the first title that is not empty on as `session_title` (without usage), for
a new session that was not opened with a title, whenever it arrives. Later,
repeated or cleared titles are ignored, as is the `updatedAt` timestamp.

```toml
# ~/.config/agentcode/config.toml
[agents.gemini]
driver = "acp"
command = ["gemini", "--acp"]

[agents.mine]
driver = "acp"
command = ["python", "-m", "my_agent"]
```

### 5.4 Native (`ac-agent`, `ac-llm`, `ac-tools`, Rust)

Our own loop. Section 8.

## 6. The stdio driver protocol

An out-of-process driver is a program that reads and writes line-delimited
JSON-RPC on stdio. The methods mirror `DriverSession` one to one and the
payloads are the same `ac-protocol` types, so TypeScript drivers get their
types from `packages/protocol` and `packages/driver-sdk`.

| Direction | Method | Mirrors |
|-----------|--------|---------|
| host to driver | `driver/initialize` | `descriptor` |
| host to driver | `driver/probe` | `probe` |
| host to driver | `session/open` | `open`; returns capabilities |
| host to driver | `turn/start`, `turn/steer`, `turn/interrupt` | |
| host to driver | `request/resolve` | `resolve_request` |
| host to driver | `session/set_config`, `session/fork`, `session/rewind`, `session/close` | |
| host to driver | `driver/shutdown` | asks the driver process to exit cleanly |
| driver to host | `driver/event` (notification) | one `DriverEvent` |

One driver process serves many sessions. The host chooses the driver-side
session id and passes it in `session/open`, so events sent while the session
is still opening already carry it; `session/open` returns `{capabilities,
config, resume_token?}`. The driver protocol has its own version number,
`DRIVER_PROTOCOL_VERSION`, exchanged in `driver/initialize`. The host restarts
a crashed driver and resumes sessions whose driver declares `resume`.

```toml
[agents.custom]
driver = "ext"
command = ["node", "/path/to/my-driver.js"]
```

## 7. Three ways to bring an agent

| You have | Do this |
|----------|---------|
| A prompt, a model and a set of rules | Write an agent file (section 9). Runs on the native driver, or on Claude or Codex as a preset. |
| An agent program in any language | Make it speak ACP. Three lines of config. |
| A harness with features ACP cannot express | Write a stdio driver with `packages/driver-sdk`, as the Claude bridge does. |

## 8. The native loop

### 8.1 Model providers (`ac-llm`)

```rust
#[async_trait]
pub trait ModelProvider: Send + Sync {
    async fn models(&self) -> Result<Vec<ModelInfo>, LlmError>;
    async fn stream(&self, req: ModelRequest) -> Result<ModelStream, LlmError>;
}
```

`ModelRequest` is provider-neutral: system text, messages made of content
blocks (text, image, tool use, tool result, reasoning), tool definitions,
effort, output limit. `ModelStream` yields text deltas, reasoning deltas, tool
call deltas, usage, and a stop reason.

First build:

| Provider | API | Notes |
|----------|-----|-------|
| `anthropic` | Messages API over HTTP with SSE | There is no official Rust SDK, so this is direct HTTP. |
| `openai` | Responses API | |
| `openai_compatible` | Chat Completions | Ollama, llama.cpp, vLLM, OpenRouter and similar. |

Rules for the Anthropic provider, from the current API reference:

- Always stream.
- Thinking is adaptive (`thinking: {type: "adaptive"}`), with
  `display: "summarized"` when reasoning is shown. Depth is set with
  `output_config.effort`. No `budget_tokens`, no sampling parameters, no
  assistant prefill, no forced `tool_choice`.
- History is append-only. Thinking blocks are passed back unchanged. Recent
  models reject edited history, which constrains compaction (8.4).
- Handle `stop_reason` values `refusal` and `pause_turn` explicitly.
- Prompt caching: stable order of tools, then system, then messages, with
  cache breakpoints; verify with `cache_read_input_tokens`.
- Client tools set `eager_input_streaming: true`, and tool input is validated
  against its schema before the tool runs.
- All tool results for one assistant message go back in one user message.
- Model limits come from the Models API, not from constants.

Model ids are written `provider/model`, for example
`anthropic/claude-opus-5-5`. A bundled catalog supplies context sizes and list
prices for cost estimates. `agentcode models refresh` updates it on request;
nothing fetches it automatically.

API keys are read from environment variables or from a file with mode 0600
named in the config. They are not stored in the database.

### 8.2 Tools (`ac-tools`)

```rust
#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;      // name, description, JSON Schema, ToolKind
    async fn run(&self, input: Value, cx: &dyn ToolContext) -> ToolResult;
}
```

`ToolContext` gives a tool the workspace root, a way to ask for permission, a
way to stream output, and cancellation.

Built in: `read`, `write`, `edit` (exact string replacement), `glob`, `grep`,
`bash`, `web_fetch`, `todo`, `task` (run a subagent), plus every tool from
configured MCP servers (stdio and HTTP). The MCP client library is the
builder's choice; the `rmcp` crate is the first candidate to evaluate.

### 8.3 Permissions

A rule is `{action, resource, effect}`.

- `action`: `read`, `edit`, `execute`, `fetch`, `mcp`, `task`.
- `resource`: a glob over a path, a command line, a URL, or `server:tool`.
- `effect`: `allow`, `ask`, `deny`.

Rules are evaluated last match wins, in the order: built-in defaults for the
session's permission mode, then user config, then project config, then the
agent file, then rules saved from "always allow" answers. `deny` in project or
user config cannot be overridden by an agent file.

The user's rules and a project's rules are written in a `[permissions]` table,
in `~/.config/agentcode/config.toml` and in a trusted project's
`.agentcode/config.toml`:

```toml
[permissions]
rules = [
  { action = "execute", resource = "cargo test*", effect = "allow" },
  { action = "edit",    resource = "secrets/**",  effect = "deny" },
]
```

A project's rules load only while the project is trusted, and they appear in
the trust preview with allow rules listed first, since an allow lets an agent
act without asking.

### 8.4 The loop (`ac-agent`)

1. Build the request: system prompt (agent file body, project `AGENTS.md`,
   environment facts), history, tools the rules do not deny outright.
2. Stream the model. Emit items and deltas.
3. Run tool calls, concurrently where the tools are read-only. Check rules;
   on `ask`, open a request and wait.
4. Append results and repeat until the model stops without calling a tool.
5. Before a request that would exceed the context budget, compact.

Compaction summarises the oldest turns into a new message and starts the next
request from the summary plus the recent turns. It builds a new history
instead of editing the old one, which satisfies the append-only rule. The full
transcript stays in the database.

Subagents are agent files with `mode: subagent`. The `task` tool runs one in a
child loop; its items carry `parent_id`.

Titles. The native loop has no harness to name a session, so when the first
turn of a new session starts (not a resumed one, not one opened with a
title), it asks the model for a title in a request of its own, beside the
turn: the shared title instructions as the system text, one user message
with the typed text of the first prompt, no tools, no effort, and an output
limit of 400 tokens (a title needs a dozen; the rest is room for a model
that thinks first, because a request cannot turn thinking off). The model is
`title_model` (`provider/model`) when set, otherwise the session's own. The
answer is sent as `session_title` with that request's own usage, per model
with its estimated cost; it is never added to the turn's usage. The request
gives up after 20 seconds. A model no configured provider serves is not an
error: the request fails quietly and the session keeps the title the server
took from the first prompt.

Capabilities the native driver declares: resume, steer, fork, rewind
(conversation and files), images, reasoning summary, plan, questions,
subagents, per-model usage, per-turn cost, MCP passthrough, system prompt
replace, all permission modes except `auto`.

## 9. Agent files

Markdown with frontmatter, in `~/.config/agentcode/agents/` and, for a trusted
project, in `<project>/.agentcode/agents/`. The file name is the agent id.

### Project files and trust

A project can carry its own agents and MCP servers in `.agentcode/config.toml`
and `.agentcode/agents/*.md`. A repository someone has just cloned could use
those to define programs the server would run, so they are ignored until a
person trusts the project:

- A project starts untrusted. `agentcode projects config` shows what trusting
  it would load: the files, each agent and the command line it would run, each
  MCP server, what replaces what, and any problems. Nothing is loaded or run
  to produce that.
- `agentcode projects trust` shows the same and asks. Trusting needs the admin
  scope. Trust stays until `agentcode projects untrust`.
- Once trusted, the project's agents exist for that project only, marked as
  coming from the project, and take the place of an agent with the same id
  there. Edits to the files apply without a restart.
- A project's config may define agents and MCP servers and nothing else. It
  cannot change server settings, providers, listeners or the data directory;
  such tables are reported as problems and ignored.
- Files are read only from inside the project root, with limits on their
  number and size.
- When trust is revoked, the project's agents disappear at once. A session
  created on one can finish a running turn and then cannot start another.
- Trust also covers the harness's own project files: a driver is told whether
  the session's project is trusted, and the Claude driver loads only your
  user-level Claude Code settings in an untrusted project (no project hooks,
  permissions, MCP servers or `CLAUDE.md`).
- If a turn changes the project's own configuration, the server suspends the
  project's trust and says so in the session. The changed files are not
  loaded until you review them and trust the project again.

What trust does not do: it is not a sandbox. It decides whether a repository's
files may define agents and commands before you have looked at them. An agent
you are already running with permission to run commands acts as you: it could
edit your own configuration, or run `agentcode projects trust` itself. A
process an agent leaves running can change files after its turn has ended,
which the server cannot tell from you editing them. The limits on a running
agent are its permission mode and rules, not project trust.

```markdown
---
description: Reviews a diff for bugs. Never edits files.
driver: native                 # native | claude | codex
model: anthropic/claude-opus-5-5
effort: high
mode: primary                  # primary | subagent | all
permission_mode: plan
permissions:
  - { action: read,    resource: "**",        effect: allow }
  - { action: execute, resource: "git diff*", effect: allow }
  - { action: execute, resource: "*",         effect: ask }
  - { action: edit,    resource: "**",        effect: deny }
mcp: [github]
---
You are a code reviewer. Read the diff before anything else...
```

On the native driver every field applies. On `claude` and `codex` the file is
a preset: the body is appended to the harness's system prompt where the driver
declares `system_prompt: Append`, `model`, `effort` and `permission_mode` set
the session config, and `mcp` is passed through. `permissions` rules apply to
the native driver only; the other harnesses enforce their own modes, and the
agent list says so when a file's rules will not be enforced.

## 10. Checkpoints and rewinding

The server takes a checkpoint before and after each turn (see
[architecture.md](architecture.md), D11). `workspace/revert` with `to_turn`
restores the state before that turn: it undoes that turn and every later one.
A driver's `rewind` takes the same meaning. It behaves by capability:

| Driver's `rewind` | Revert does |
|-------------------|-------------|
| `ConversationAndFiles` | Driver rewinds both. Server verifies files against its checkpoint. |
| `Conversation` | Server restores files; driver rewinds the conversation. |
| `None` | Refused unless `files_only` is set. With `files_only` the server restores files and adds a `files_reverted` notice the agent sees at the start of the next turn. |

## 11. Testing drivers

- `ac-driver-api` ships a **conformance kit**: a suite any driver must pass
  (turn lifecycle ordering, every started item completes, interrupt ends the
  turn, a declared capability works, an undeclared one returns `Unsupported`).
- A **mock driver** plays scripted event sequences. Server and client tests
  use it; no test calls a real model.
- Each external driver keeps **recorded transcripts** of the real harness and
  replays them in tests, so a harness upgrade shows up as a fixture diff.

## 12. Later

- ACP v2 once it leaves preview.
- A driver for Anthropic's hosted Managed Agents, where the loop and sandbox
  run on Anthropic's side.
- `agentcode acp`: expose any agentcode agent as an ACP agent, so editors that
  already speak ACP can use the server without a plugin.
- Client-provided tools: an MCP server run by agentcode whose tools are
  fulfilled by connected editors (diagnostics, open buffers, selection).
