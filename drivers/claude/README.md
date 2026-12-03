# @agentcode/driver-claude

The Claude agent: a small Node program that drives the Claude the user
installed through the official Claude Agent SDK and speaks the stdio driver
protocol (`docs/agents.md` section 6) to the agentcode server. Built on
`@agentcode/driver-sdk`.

- Owner: work package **C7** (see `docs/build-plan.md` and `AGENTS.md`).
- Governed by: `docs/agents.md` section 5.2; `docs/architecture.md` section 8
  (D7) and section 11 (O1, the six rules).

## Versions

- Built against **`@anthropic-ai/claude-agent-sdk` 0.3.334** (its
  `claudeCodeVersion` is 2.1.334), read from the SDK's own type declarations
  and the documentation at <https://code.claude.com/docs/en/agent-sdk/typescript>
  and the pages it links (streaming input, user input and approvals,
  permissions, sessions, cost tracking), as of 2026-12-02.
- The version is pinned exactly in `package.json`. 0.3.335 was a few hours old
  and inside the workspace's minimum-release-age window, so 0.3.334 was taken.
- `claude --version` on the build machine reported 2.1.335. The bridge works
  with whatever version the user installed; the SDK speaks to it over its
  stream-JSON control protocol.

## The SDK's licence

`@anthropic-ai/claude-agent-sdk` is licensed under Anthropic's own terms
(`SEE LICENSE IN README.md` in the package), not an open-source licence. It is
the one allowed exception to the repository's licence rule (AGENTS.md rule 10),
on these conditions, which this package keeps:

- It is an ordinary npm dependency that the user's package manager installs.
- It is never vendored, copied or bundled: `build.config.mjs` marks every
  `@anthropic-ai/*` import external, so `dist/main.mjs` loads the SDK from
  `node_modules` at run time.

Note for packaging: the SDK lists per-platform packages
(`@anthropic-ai/claude-agent-sdk-<platform>`) as optional dependencies, which
carry a Claude binary of their own. The bridge never uses it (it always passes
`pathToClaudeCodeExecutable`, see below). Whether installs should skip those
optional packages is a root `pnpm-workspace.yaml` decision for the lead.

## The six rules (architecture.md section 11, O1)

- **1. Run the user's Claude, unmodified**: `pathToClaudeCodeExecutable` is always set: the agent's `path` setting, or `claude` found on `PATH`. Nothing is shipped, downloaded or patched. When none is found, `probe` says "not installed" and points to <https://code.claude.com/docs/en/setup>.
- **2. No login flow**: There is none. When Claude is not signed in, `probe` says: "Run `claude` in a terminal and sign in there."
- **3. Never read, store or forward credentials**: The bridge opens no Claude file except through the SDK's own session helpers (transcripts, for fork and rewind). `agent_settings` keys that look like a credential, values that look like an Anthropic key, and any `env` key are refused with `invalid_params`. Of the account Claude reports at startup, only two facts are kept: signed in or not, and how it pays.
- **4. Environment passed through, no auth method restricted**: The SDK's `env` option is never set, so Claude inherits the bridge's environment unchanged (`ANTHROPIC_API_KEY`, Bedrock, Vertex, Foundry switches, `CLAUDE_CONFIG_DIR`, all as the user set them). No setting changes how Claude signs in.
- **5. No account pooling or switching**: The bridge has no notion of accounts. A second Claude agent with another `CLAUDE_CONFIG_DIR` needs its own bridge process started with that environment (see "Wiring").
- **6. Never named "Claude Code"**: The driver's display name is "Claude"; user-facing text says "Claude".

## How agentcode concepts map

- **open**: `query()` in streaming input mode, `includePartialMessages`, `sessionId` set to a new uuid; `initializationResult()` gives models, slash commands and account state
- **resume**: `resume` with the session id from the token; a token whose session has no transcript yet (no turn ran) starts fresh under the same id
- **start turn**: push an `SDKUserMessage` with our uuid (the turn id) and `origin: {kind: "human"}`
- **steer**: push another `SDKUserMessage` while the turn runs, with a uuid derived from the turn id (`steerId`); the turn ends at the result that leaves none of its prompts pending (`user_message_uuids`; `queued_turn_count` only for a Claude that names no prompts). Output stamped (`user_message_uuid`) with a prompt of a turn that already ended (interrupted or closed) is dropped, and its permission asks are denied, so it never lands in the next turn
- **interrupt**: `Query.interrupt()`; open requests are withdrawn first; the turn ends `interrupted` at the next result, or after 15 s without one
- **fork**: `forkSession(id, {dir, upToMessageId})` with the last transcript entry of the chosen turn, its steered prompts included; the new session id goes in the returned token
- **rewind**: `rewindFiles(turnId)` (with `enableFileCheckpointing`, the default), then the query is restarted with `resume` and `resumeSessionAt` the entry before that turn
- **set model, effort, mode**: `setModel()`, `applyFlagSettings({effortLevel})`, `setPermissionMode()`; all `immediate`
- **permission modes**: `ask`=`default`, `accept_edits`=`acceptEdits`, `plan`=`plan`, `auto`=`auto`, `full_access`=`bypassPermissions` (`allowDangerouslySkipPermissions` is set so the mode can be switched to later)
- **items**: text blocks: `agent_message`; thinking blocks: `reasoning` (summarised); `tool_use`: `tool_call`; `stream_event` deltas stream text; tool results complete tool calls
- **tool calls**: kind from the tool (`Bash` execute with a terminal block, `Edit`/`Write`/`MultiEdit` edit with diffs, from Claude's structured patch once done, `Read` read, `Glob`/`Grep` search, `WebFetch`/`WebSearch` fetch, `Agent`/`Task` subagent, `mcp__*` mcp)
- **subagents**: `parent_tool_use_id` becomes the items' `parent_id`
- **plan**: `TodoWrite` (and the task tools) update one `plan` item per turn
- **requests**: `canUseTool`: a `permission` request with allow once, one option per SDK suggestion (allow always, or for the session), deny; a denial note goes back as the message Claude sees. `AskUserQuestion`: a `question` request (option previews go in the option's description); answers go back as `{questions, answers}` keyed by question text
- **what a request shows**: the title is one line (line breaks shown as `⏎`, control and bidi characters as `<U+XXXX>`, and a note when it has several lines or is cut). The description holds the whole call, never shortened (`src/describe.ts`): every line of a command, a write's path and content, an edit's old and new text, the full URL of a fetch, an MCP tool's server (and where it is configured), tool and input, a plan, and for any other tool its name and complete input; input fields without a label are listed as JSON, and invisible characters get a warning. The tool call item the request links to is in progress with the input that will run before the request opens (started by the bridge if the stream has not shown it), and its content shows the call too. Only a call too large for one protocol message (megabytes) is shortened, head and tail kept, and the text then says what is missing
- **usage**: per turn from each `result`: tokens, cost and per-model figures are the difference from the previous result's running totals; cost source `reported`; context fill from the last main-loop request
- **rate limits**: `rate_limit_event` to `rate_limit`
- **notices**: compaction (`compact_boundary`), retries (`api_retry`), a sign-in failure
- **crash**: the message stream ending or throwing ends the session with `fatal` (`crashed`)

Capabilities: resume, steer, fork, images, MCP pass-through, plan, questions,
subagents, rate limits; rewind `conversation_and_files` (`conversation` with
`file_checkpointing: false`); reasoning `summary`; usage `per_model`; cost
`cumulative`; system prompt `append` (the Claude preset plus the agent file's
body).

## Settings

`agent_settings` for a Claude agent:

| Key                  | Meaning                                                                                                  |
| -------------------- | -------------------------------------------------------------------------------------------------------- |
| `path`               | The `claude` program. Default: `claude` on `PATH`.                                                       |
| `file_checkpointing` | `true` (default) lets rewind restore files too.                                                          |
| `setting_sources`    | Which Claude settings files load: any of `"user"`, `"project"`, `"local"`. Default: all, as Claude does. |

## Wiring (for the host)

- Build: `pnpm --filter @agentcode/driver-claude run build` writes
  `dist/main.mjs`. Run it with `node drivers/claude/dist/main.mjs`; it reads
  the protocol on stdin, writes it on stdout and logs to stderr.
- One process serves many sessions, but they share its environment. Agents
  whose environment differs (for example `CLAUDE_CONFIG_DIR`) need one bridge
  process per environment.

## Limits

- Rewinding to before the first turn is refused (`invalid_state`): there is no
  transcript entry to resume at.
- After a rewind, the resume token still names the same Claude session. If the
  bridge restarts before another turn runs, resuming may reopen the
  conversation as it was before the rewind (Claude resumes the latest branch
  of its transcript; not verified).
- After a resume or fork, Claude's running totals include restored spend, so
  the first turn reports tokens from its own `usage` and leaves cost and
  per-model figures out.
- A `/clear` typed as a prompt starts a new Claude session id; the resume token
  keeps the old one.
- An MCP stdio server's `cwd` is not passed (the SDK's stdio config has no
  working directory).

## Tests

`src/fake.ts` is a fake SDK fed with **hand-written** messages following the
documented shapes, not recordings. The tests cover text, reasoning and command
streaming, edits and diffs, the plan, subagents, steering, permissions with
suggestions and denial notes, questions, interrupt (with and without Claude's
answer), a crash of the Claude process, close, config changes, rate limits,
resume, fork, rewind and the probe. Nothing starts Claude or calls a model.

Check this package with `just check-pkg driver-claude`.
