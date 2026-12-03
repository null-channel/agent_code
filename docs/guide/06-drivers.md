# 6. Writing your own driver

Most agent programs do not need a driver of their own: if yours speaks ACP,
three lines of configuration connect it ([chapter 5](05-agents.md)). Write a
driver when the program you want to drive has features ACP cannot express,
or no protocol at all.

A driver is a program the server starts. It reads JSON-RPC requests on its
standard input and writes answers and events on its standard output, one JSON
message per line: the **stdio driver protocol**. The Claude agent is built
this way. You connect a driver with `driver = "ext"`:

```toml
[agents.hello]
driver = "ext"
name = "Hello"
command = ["node", "/home/you/hello-driver/dist/main.mjs"]
```

| Key | Meaning |
|-----|---------|
| `command` | Required. The program and its arguments, as a list (or a single program as a string). It is run directly, not through a shell. |
| `env` | Extra environment variables for the driver process, as a table. It also gets the server's environment. |

All keys of the agent table (or agent file) other than the common ones
(`driver`, `name`, `description`, `model`, `effort`, `permission_mode`, `mcp`)
reach your driver as the agent's settings, in `agent_settings`; that includes
`command` and `env`, and any key of your own.

The server starts one driver process per distinct `command` and `env`, shares
it between all sessions of the agents that use it, and stops it after a
minute without sessions. A process that does not answer in time is killed,
and its sessions end with an error.

The examples in this chapter are also in [`examples/`](examples/).

## In TypeScript, with the driver SDK

The package `@agentcode/driver-sdk` in `packages/driver-sdk` of the source
checkout does the protocol work: it reads and writes the lines, answers the
handshake, runs one call per session at a time, and checks that the events
you send come in a valid order. You implement a `Driver` object. Its README
describes everything it offers.

The package is not published; you build against the checkout, which must
have its dependencies installed (`just build` does that).

### A complete minimal driver

This driver answers every prompt with "Hello. You said: " and the prompt.
Make a directory with two files.

`main.ts`:

```ts
// A minimal agentcode driver: every turn answers "Hello" and repeats the prompt.
import type { ContentBlock } from "@agentcode/protocol";
import {
  baseCapabilities,
  type Driver,
  lowerInput,
  notFound,
  runStdioDriver,
  unsupported,
} from "@agentcode/driver-sdk";

let turns = 0;

const driver: Driver = {
  descriptor: { kind: "hello", name: "Hello", version: "0.1.0" },

  // Called for `agentcode agents --probe` and when the server starts.
  probe: async () => ({ installed: true, authenticated: true, models: [], config: [] }),

  // Called for each new session. `events` sends what happens in the session.
  open: async (params, events) => ({
    result: { capabilities: baseCapabilities(), config: params.config ?? {} },
    session: {
      async startTurn(input: ContentBlock[]) {
        const turnId = `t${++turns}`;
        const itemId = `${turnId}-reply`;
        events.startTurn(turnId);
        events.itemStarted({ id: itemId, status: "in_progress", kind: "agent_message", text: "" });
        events.itemDelta(itemId, "text", "Hello. You said: ");
        events.itemDelta(itemId, "text", lowerInput(input).text);
        events.completeOpenItem(itemId);
        events.completeTurn("end_turn");
      },
      async interrupt() {},
      async resolveRequest(requestId: string) {
        throw notFound(`no open request ${requestId}`);
      },
      async setConfig() {
        throw unsupported("config");
      },
      async close() {},
    },
  }),
};

void runStdioDriver(driver);
```

`vite.config.mjs`, which bundles `main.ts` and the SDK into one file that
plain Node runs:

```js
// Bundles main.ts and the driver SDK into dist/main.mjs, which plain Node runs.
// AGENTCODE_SRC is the agentcode source checkout (default ~/code/agentcode).
const src = process.env.AGENTCODE_SRC ?? `${process.env.HOME}/code/agentcode`;

export default {
  resolve: {
    alias: { "@agentcode/driver-sdk": `${src}/packages/driver-sdk/src/index.ts` },
  },
  build: {
    ssr: "main.ts",
    outDir: "dist",
    target: "node18",
    minify: false,
    rollupOptions: { output: { entryFileNames: "main.mjs", format: "es" } },
  },
  ssr: { noExternal: true },
};
```

Build it with the Vite that the checkout installed:

```sh
cd ~/hello-driver
AGENTCODE_SRC=~/code/agentcode ~/code/agentcode/node_modules/.bin/vite build
```

```
dist/main.mjs  30.89 kB │ gzip: 8.99 kB
✓ built in 16ms
```

Add the agent to `~/.config/agentcode/config.toml`, restart the server, and
try it:

```toml
[agents.hello]
driver = "ext"
name = "Hello"
command = ["node", "/home/you/hello-driver/dist/main.mjs"]
```

```sh
agentcode agents
```

```
ID      NAME    DRIVER  STATE      NOTES
...
hello   Hello   ext     available
```

```sh
agentcode run --agent hello "how are you?"
```

```
Hello. You said: how are you?
```

### What to know when you go further

- `descriptor.kind` names your driver in the server's log (the
  `driver initialized` line). The agent table says `driver = "ext"`, and so
  does the DRIVER column of `agentcode agents`.
- `probe` tells the server whether your harness is installed and signed in,
  and which models and options it offers. It must not throw.
- `open` returns the session's **capabilities**: what it can do (resume,
  steer, fork, rewind, images, reasoning, plans, questions, subagents, usage
  and cost reporting, permission modes, config options, slash commands).
  Start from `baseCapabilities()`, which has everything off, and turn on only
  what you implement. Clients hide what a session does not declare, and the
  server never imitates a missing capability.
- A turn starts only when the server calls `startTurn`. Send `startTurn`
  first and `completeTurn` last. Never send a message item for the user's
  prompt; the server records it.
- `lowerInput(input)` turns file references, selections and diagnostics into
  text the same way the built-in drivers do. A file reference is a path for
  your agent to read, not file content.
- To ask the person something, open a request (`events.requestOpened`); the
  answer arrives in `resolveRequest`.
- Throw `unsupported(capability)`, `invalidParams(message)`,
  `notFound(message)` or `invalidState(message)` from a method to answer with
  that error.
- Write logs to standard error. Standard output carries only the protocol.
- `DriverHarness` in the SDK runs a driver in memory for tests: real JSON
  lines, no process.

## In any language: the stdio driver protocol

The protocol is JSON-RPC 2.0, one message per line on standard input and
output, each line at most 16 MiB. The server (the host) sends requests; the
driver answers each one and sends events as `driver/event` notifications.
One driver process serves many sessions, so every session call and every
event names its session with a `session_id` the host chose.

The exact message shapes are in the generated JSON Schema,
[`schema/protocol.schema.json`](../../schema/protocol.schema.json) (the
`Driver*` definitions and everything they refer to), and as TypeScript types
in [`packages/protocol`](../../packages/protocol).

### Methods

| Method | Params | Result |
|--------|--------|--------|
| `driver/initialize` | `{protocol, host: {name, version}}` | `{protocol, driver: {kind, name, version}}`. Answer with the lower of the host's `protocol` and yours (currently 1). Always the first call. |
| `driver/probe` | `{agent_id, agent_settings}` | `{installed, version?, authenticated?, message?, models, config, capabilities?}` |
| `session/open` | `{session_id, agent_id, agent_settings, cwd, resume?, config, system_prompt?, mcp_servers}` | `{capabilities, config, resume_token?}` |
| `turn/start` | `{session_id, input}` | `{}`. `input` is the list of content blocks the person sent. |
| `turn/steer` | `{session_id, input}` | `{}`. Adds input to the running turn; only with the `steer` capability. |
| `turn/interrupt` | `{session_id}` | `{}` |
| `request/resolve` | `{session_id, request_id, resolution}` | `{}` |
| `session/set_config` | `{session_id, key, value}` | `{effect}`: `immediate`, `next_turn` or `restart_required` |
| `session/fork` | `{session_id, turn_id?}` | `{resume_token}`; only with the `fork` capability |
| `session/rewind` | `{session_id, turn_id}` | `{}`; only with a `rewind` capability |
| `session/close` | `{session_id}` | `{}` |
| `driver/shutdown` | `{}` | `{}`. Close every session, answer, then exit with status 0. |

`cwd` is the directory the session works in. `agent_settings` holds the
agent's settings from the configuration. `resume`, when present, is a token
your driver returned earlier (`resume_token`) to reopen a session.

A failed call is answered with a JSON-RPC error:

| Code | Meaning |
|------|---------|
| -32005 | unsupported: `data.capability` names what is missing |
| -32602 | invalid params |
| -32003 | not found |
| -32007 | invalid state |

### Events

`driver/event` notifications carry `{session_id, event}`. The event's `type`
is one of:

| `type` | Fields | Meaning |
|--------|--------|---------|
| `ready` | `config`, `resume_token?`, `capabilities?` | The session is open. Send it once, before the `session/open` answer. |
| `turn_started` | `turn_id` | A turn began. Only after `turn/start`. |
| `item_started` | `item` | Something began: a message, reasoning, a tool call, a plan. |
| `item_delta` | `item_id`, `channel` (`text` or `output`), `text` | Streamed text or command output for an item in progress. |
| `item_updated` | `item_id`, `patch` | A change to an item in progress. |
| `item_completed` | `item` | The item's final content. |
| `request_opened` | `request` | A permission request or a question for the person. |
| `request_withdrawn` | `request_id` | The agent stopped waiting for an answer. |
| `usage` | `usage` | Running totals for the turn. |
| `rate_limit` | `info` | A rate-limit report; only with the `rate_limits` capability. |
| `config_changed` | `config`, `capabilities?` | The agent changed its model or mode by itself. |
| `turn_completed` | `turn_id`, `stop_reason`, `usage?` | The turn ended. `stop_reason` is for example `end_turn` or `interrupted`. |
| `fatal` | `error` | The driver cannot continue with this session. |

Every started item must be completed before its turn completes. Item ids,
turn ids and request ids are yours; they only need to be unique within a
session.

### A complete minimal driver in Python

The same driver as above, without the SDK. Capabilities are an empty object,
which means everything is off.

```python
#!/usr/bin/env python3
"""A minimal agentcode driver in Python, speaking the stdio driver protocol.

Every turn answers "Hello. You said: " followed by the prompt's text.
"""
import json
import sys

turns = 0


def send(msg):
    msg["jsonrpc"] = "2.0"
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def event(session_id, ev):
    send({"method": "driver/event", "params": {"session_id": session_id, "event": ev}})


def reply(rid, result):
    send({"id": rid, "result": result})


for line in sys.stdin:
    msg = json.loads(line)
    method, rid, p = msg.get("method"), msg.get("id"), msg.get("params") or {}

    if method == "driver/initialize":
        reply(rid, {"protocol": min(p["protocol"], 1),
                    "driver": {"kind": "hello-py", "name": "Hello (Python)", "version": "0.1.0"}})
    elif method == "driver/probe":
        reply(rid, {"installed": True, "models": [], "config": []})
    elif method == "session/open":
        event(p["session_id"], {"type": "ready", "config": {}})
        reply(rid, {"capabilities": {}, "config": {}})
    elif method == "turn/start":
        sid = p["session_id"]
        turns += 1
        turn, item = f"t{turns}", f"t{turns}-reply"
        text = " ".join(b["text"] for b in p["input"] if b.get("type") == "text")
        event(sid, {"type": "turn_started", "turn_id": turn})
        event(sid, {"type": "item_started", "item": {
            "id": item, "status": "in_progress", "kind": "agent_message", "text": ""}})
        event(sid, {"type": "item_delta", "item_id": item, "channel": "text",
                    "text": "Hello. You said: " + text})
        event(sid, {"type": "item_completed", "item": {
            "id": item, "status": "completed", "kind": "agent_message",
            "text": "Hello. You said: " + text}})
        event(sid, {"type": "turn_completed", "turn_id": turn, "stop_reason": "end_turn"})
        reply(rid, {})
    elif method in ("turn/interrupt", "session/close", "request/resolve"):
        reply(rid, {})
    elif method == "driver/shutdown":
        reply(rid, {})
        break
    elif rid is not None:
        send({"id": rid, "error": {"code": -32005, "message": f"`{method}` is not supported",
                                   "data": {"capability": method}}})
```

```toml
[agents.hello-py]
driver = "ext"
command = ["python3", "/home/you/hello_driver.py"]
```

```sh
agentcode run --agent hello-py "how are you?"
```

```
Hello. You said: how are you?
```

A real driver also handles interrupts while a turn runs (end it with
`turn_completed` and stop reason `interrupted`), reads `agent_settings` and
`config`, and declares the capabilities it implements.

### Talking to a driver by hand

To see the protocol, send requests to a driver yourself. The pauses let each
answer arrive before the next request; a driver may handle requests that
arrive together concurrently, so without them the lines can come in another
order.

```sh
{
  echo '{"jsonrpc":"2.0","id":1,"method":"driver/initialize","params":{"protocol":1,"host":{"name":"agentcode","version":"0.1.0"}}}'
  sleep 1
  echo '{"jsonrpc":"2.0","id":2,"method":"session/open","params":{"session_id":"s1","agent_id":"hello","cwd":"/tmp"}}'
  sleep 1
  echo '{"jsonrpc":"2.0","id":3,"method":"turn/start","params":{"session_id":"s1","input":[{"type":"text","text":"hi"}]}}'
  sleep 1
} | node dist/main.mjs
```

The TypeScript driver above answers (the capabilities shortened):

```
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"driver":{"kind":"hello","name":"Hello","version":"0.1.0"}}}
{"jsonrpc":"2.0","method":"driver/event","params":{"session_id":"s1","event":{"type":"ready","config":{}}}}
{"jsonrpc":"2.0","id":2,"result":{"capabilities":{…},"config":{}}}
{"jsonrpc":"2.0","method":"driver/event","params":{"session_id":"s1","event":{"type":"turn_started","turn_id":"t1"}}}
{"jsonrpc":"2.0","method":"driver/event","params":{"session_id":"s1","event":{"type":"item_started","item":{"id":"t1-reply","status":"in_progress","kind":"agent_message","text":""}}}}
{"jsonrpc":"2.0","method":"driver/event","params":{"session_id":"s1","event":{"type":"item_delta","item_id":"t1-reply","channel":"text","text":"Hello. You said: "}}}
{"jsonrpc":"2.0","method":"driver/event","params":{"session_id":"s1","event":{"type":"item_delta","item_id":"t1-reply","channel":"text","text":"hi"}}}
{"jsonrpc":"2.0","method":"driver/event","params":{"session_id":"s1","event":{"type":"item_completed","item":{"id":"t1-reply","status":"completed","kind":"agent_message","text":"Hello. You said: hi"}}}}
{"jsonrpc":"2.0","method":"driver/event","params":{"session_id":"s1","event":{"type":"turn_completed","turn_id":"t1","stop_reason":"end_turn"}}}
{"jsonrpc":"2.0","id":3,"result":{}}
```
