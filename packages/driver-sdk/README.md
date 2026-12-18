# @agentcode/driver-sdk

Write an out-of-process agentcode driver in TypeScript. The driver speaks the
stdio driver protocol (`docs/agents.md` section 6): line-delimited JSON-RPC 2.0
on stdin and stdout, one message per line. Types come from
`@agentcode/protocol`; the rules a driver keeps are in the module docs of
`crates/ac-driver-api/src/driver.rs`.

- Owner: work package **C7** (see `docs/build-plan.md` and `AGENTS.md`).
- Governed by: `docs/agents.md` sections 2, 3, 6 and 7.

## What it gives you

- `Driver`, `DriverSessionHandler`, `OpenedSession`: The typed driver object. One method per protocol method.
- `serveDriver(driver, channel)`: The protocol loop: parses lines, dispatches, answers, sends `driver/event`. Handles `driver/initialize` (agrees on the lower protocol version) and `driver/shutdown` (closes every session, answers, resolves).
- `runStdioDriver(driver)`: `serveDriver` on stdin/stdout, then `process.exit`. stdout carries only protocol lines; log to stderr.
- `SessionEmitter`: The per-session event helper (below).
- `DriverError`, `unsupported`, `invalidParams`, `notFound`, `invalidState`, `crashed`: Typed errors; thrown from a method, they become the same JSON-RPC error the Rust `DriverError::to_error_object` builds.
- `lowerInput` and the `render*` helpers: The default lowering of `file`, `selection` and `diagnostics` blocks, matching `ac-driver-api`'s Rust rendering.
- `baseCapabilities()`: Capabilities with everything off, to spread from.
- `DriverHarness`: An in-memory host for tests: real JSON lines, no process.
- `checkEventSequence(events)`: The ordering rules as a checker, for tests.
- `createEchoDriver()`: A tiny example driver (`src/example/`).

## The dispatcher

- `driver/initialize` must come first; anything else before it is
  `invalid_state` (except `driver/shutdown`).
- Calls for one session run one at a time in arrival order. Calls for
  different sessions, and `driver/probe`, run concurrently.
- `session/open`: the dispatcher gives `open` a `SessionEmitter`. Events emitted
  while `open` runs are held back. When `open` succeeds, `ready` is sent (built
  from the open result unless the driver sent its own), then the held events,
  then the answer. When `open` throws, nothing is sent.
- Optional methods (`steer`, `fork`, `rewind`) missing from the handler are
  answered `unsupported` naming the capability.
- `session/close` on an unknown or closed session is `{}`. After close the
  emitter drops everything.
- `driver/shutdown` first lets calls still in flight finish (up to 5 s), then closes
  every session, then calls the driver's `shutdown`, and answers. End of input does
  the same without an answer. A `session/open` still running then is closed as soon
  as it completes and answers `invalid_state`; closing waits for it.
- An event larger than the message limit is dropped on the wire, so
  `requestOpened` refuses a request over `MAX_EVENT_PAYLOAD_BYTES`. `shortenText`
  and `fitJson` fit text and JSON to a byte budget, keeping head and tail and
  saying in the text how much is left out.
- A message over `MAX_MESSAGE_BYTES` is refused (incoming) or dropped with a log
  line (an outgoing event).

## The session helper

`SessionEmitter` makes invalid sequences hard to send. It throws
`SequenceError` (a driver bug) instead of sending:

- a second running turn, or a reused turn, item or request id;
- a delta or update for an item not in progress, or a delta on a channel that
  does not fit the item;
- a final status in `itemUpdated` (use `itemCompleted` or `completeOpenItem`);
- a `user_message` item, or a `parent_id` never sent;
- a `plan` item, `reasoning` item, subagent tool call, `question` request or
  `rate_limit` the capabilities do not allow.

It also does the bookkeeping: it remembers each open item's body with every
delta applied, so `completeOpenItem(id, status)` completes it with what
accumulated; `completeTurn(stopReason)` withdraws open requests, completes
(`end_turn`) or cancels (otherwise) every item still in progress, then sends
`turn_completed`; `startTurn` first completes items started outside a turn;
`usage` strips the server-measured `duration_ms` and `changes`; after `fatal`
or `close` nothing more is sent.

### Naming the session

`sessionTitle(title, usage?)` sends `session_title`, the agent's name for the
session. It mirrors the Rust `EventEmitter::session_title`: an empty title
(after trimming) or a second title for the session throws `SequenceError`;
`isTitled` says whether one was sent. Pass `usage` only when the driver made a
model call of its own for the title (the server records it as a usage row with
purpose `title`); leave it out when the harness named the session itself at no
extra cost. Server-measured fields are stripped, as in `usage`.

When to call it is the driver's decision, by the rule in `docs/agents.md`: at
most once, for the first turn of a new session (it may arrive after that
turn's `turn_completed`), never for a resumed session, and not at all when
`DriverOpenParams.title` is present. A title the driver cannot get is not an
error: log it and send nothing. `checkEventSequence` flags an empty or second
title.

## A driver in a few lines

```ts
import { baseCapabilities, type Driver, runStdioDriver } from "@agentcode/driver-sdk";

const driver: Driver = {
  descriptor: { kind: "mine", name: "Mine", version: "0.1.0" },
  probe: async () => ({ installed: true, models: [], config: [] }),
  open: async (params, events) => ({
    result: { capabilities: baseCapabilities(), config: params.config ?? {} },
    session: {
      async startTurn(input) {
        events.startTurn("t1");
        events.itemCompleted({ id: "a1", status: "completed", kind: "agent_message", text: "hi" });
        events.completeTurn("end_turn");
      },
      async interrupt() {},
      async resolveRequest() {},
      async setConfig() {
        return "immediate";
      },
      async close() {},
    },
  }),
};

void runStdioDriver(driver);
```

Test it with `DriverHarness.start(driver)`, `harness.call("session/open", ...)`,
`harness.waitFor(sessionId, "turn_completed")` and `harness.violations(sessionId)`.

## Running a driver built on this package

The package exports TypeScript sources. A driver that runs under plain Node is
bundled first (the Claude bridge does this with `vite build`, see
`drivers/claude/README.md`).

Check this package with `just check-pkg driver-sdk`.

## Reporting subagents

Set `subagents: true` in your capabilities. During a turn, call
`startSubagent` once per delegation with a unique item ID. Your driver runs
the child and enforces its permissions. The helper reports its activity in
the parent session, using the same tool kind and parent IDs as a native
agent's `task` tool.

```ts
import { startSubagent } from "@agentcode/driver-sdk";

const child = startSubagent(events, {
  id: "task-1",
  agent: "scout",
  description: "Find the parser",
  prompt: "Which file parses command-line flags?",
});
child.step({ id: "msg-1", kind: "agent_message", status: "completed", text: "Checking src/." });
child.finish("completed", "The parser is in src/args.rs.");
```

Use `parentId: child.id` to delegate another task inside this one. For a
streamed step, start it with `status: "in_progress"` and use
`events.itemDelta` and `events.completeOpenItem` with the step ID. Finish
steps before their task, and finish tasks before the turn. Report failures
with `child.finish("failed", message)` and interruptions with
`child.finish("cancelled")`. Prompts and results become session history.
