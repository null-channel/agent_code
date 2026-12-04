// A fixture driver for ac-driver-ext's tests: a small, dependency-free
// program speaking the stdio driver protocol (docs/agents.md section 6).
//
// It implements enough to pass the ac-driver-api conformance suite through
// the host, and misbehaves on request.
//
// Command-line flags (whole process):
//   --protocol=N        answer driver/initialize with protocol N
//   --exit-at-start     exit with status 7 before reading anything
//   --ignore-shutdown   answer driver/shutdown but do not exit
//   --probe-cwd         answer driver/probe with this process's working
//                       directory as the version and the probe's `cwd` as
//                       the message
//   --grandchild=DIR    start `sleep 300` sharing this process's stdout and
//                       write both pids to DIR/harness and DIR/grandchild
//
// Agent settings under `fixture` (per session):
//   ready: false        do not send a `ready` event; the host synthesises it
//   open_delay_ms: N    answer session/open after N ms (events come first)
//   usage: DETAIL       report this `usage` capability instead of `none`
//
// Turn triggers (the text of the first text block):
//   long        runs until interrupted (steer appends text)
//   permission  opens a permission request, ends when resolved
//   question    opens a question request, ends when resolved
//   crash       starts a turn, then the process exits with status 3
//   hang        never answers turn/start, nor anything after it
//   garbage     writes a line that is not JSON
//   huge        writes a 2 MiB line
//   stray       sends an event for a session that does not exist, then
//               runs a plain turn
//   fatal       answers, then sends `fatal` for this session
//   unknown     sends an event of a type no host knows, then runs a plain
//               turn
//   title       a plain turn, then `session_title` without usage after
//               `turn_completed`
//   title usage a plain turn, then `session_title` with usage
//   open title  a plain turn whose message is the session's `title` from
//               session/open (or "no title")
//   anything else: a plain turn that writes one message and ends.

import { spawn } from "node:child_process";
import { renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const flag = (name) => args.includes(`--${name}`);
const value = (name) => {
  const a = args.find((x) => x.startsWith(`--${name}=`));
  return a === undefined ? undefined : a.slice(name.length + 3);
};

if (flag("exit-at-start")) {
  process.stderr.write("fixture: exiting at start\n");
  process.exit(7);
}

const grandchildDir = value("grandchild");
if (grandchildDir !== undefined) {
  // Same process group, and it holds our stdout open.
  const child = spawn("sleep", ["300"], { stdio: ["ignore", "inherit", "ignore"] });
  const put = (name, pid) => {
    writeFileSync(join(grandchildDir, `${name}.tmp`), `${pid}\n`);
    renameSync(join(grandchildDir, `${name}.tmp`), join(grandchildDir, name));
  };
  put("grandchild", child.pid);
  put("harness", process.pid);
  child.unref();
}

const PROTOCOL = Number(value("protocol") ?? 1);
const sessions = new Map();
let hung = false;

process.stderr.write(`fixture driver started (pid ${process.pid})\n`);
process.stderr.write('{"jsonrpc":"2.0","method":"driver/event"} <- stderr is never parsed\n');

function write(msg) {
  process.stdout.write(`${JSON.stringify(msg)}\n`);
}
function reply(id, result) {
  write({ jsonrpc: "2.0", id, result });
}
const RPC = {
  invalid_params: -32602,
  not_found: -32003,
  invalid_state: -32007,
  unsupported: -32005,
};
function fail(id, code, message, capability) {
  const driver = { code, message };
  const data = { driver };
  if (capability !== undefined) {
    driver.capability = capability;
    data.capability = capability;
  }
  write({
    jsonrpc: "2.0",
    id,
    error: { code: RPC[code] ?? -32006, message: `${code}: ${message}`, data },
  });
}
function emit(sessionId, event) {
  write({ jsonrpc: "2.0", method: "driver/event", params: { session_id: sessionId, event } });
}

const CAPABILITIES = {
  resume: true,
  steer: true,
  fork: false,
  rewind: "none",
  images: false,
  reasoning: "none",
  plan: false,
  questions: true,
  subagents: false,
  usage: "none",
  cost: "none",
  rate_limits: false,
  mcp_passthrough: false,
  system_prompt: "none",
  permission_modes: ["ask", "plan"],
  config: [
    {
      key: "model",
      label: "Model",
      kind: "select",
      choices: [
        { value: "fast", label: "Fast" },
        { value: "slow", label: "Slow" },
      ],
    },
  ],
  commands: [],
};

function capsOf(s) {
  const usage = s.settings.fixture?.usage;
  return usage === undefined ? CAPABILITIES : { ...CAPABILITIES, usage };
}

function configOf(s) {
  const c = { ...s.config, options: { ...s.config.options } };
  c.options.pid = process.pid;
  c.options.marker = process.env.AC_FIXTURE_MARKER ?? "";
  c.options.has_path = process.env.PATH !== undefined;
  return c;
}

function nextId(s, prefix) {
  s.counter += 1;
  return `${prefix}${s.counter}`;
}

function startMessage(sid, s, text) {
  const item = nextId(s, "item");
  emit(sid, { type: "item_started", item: { id: item, kind: "agent_message", text: "" } });
  emit(sid, { type: "item_delta", item_id: item, channel: "text", text });
  return item;
}

function completeMessage(sid, item, text) {
  emit(sid, {
    type: "item_completed",
    item: { id: item, kind: "agent_message", status: "completed", text },
  });
}

function endTurn(sid, s, stopReason) {
  const t = s.turn;
  if (t === null) return;
  if (t.request !== null) {
    emit(sid, { type: "request_withdrawn", request_id: t.request });
  }
  if (t.item !== null) completeMessage(sid, t.item, t.text);
  emit(sid, { type: "turn_completed", turn_id: t.id, stop_reason: stopReason });
  s.turn = null;
}

function startTurn(id, sid, s, input) {
  const first = input.find((b) => b.type === "text");
  const trigger = first ? first.text.trim() : "";
  if (trigger === "hang") {
    hung = true;
    return;
  }
  const turn = { id: nextId(s, "turn"), item: null, request: null, text: "", kind: trigger };
  s.turn = turn;
  emit(sid, { type: "turn_started", turn_id: turn.id });
  switch (trigger) {
    case "long":
      turn.text = "working";
      turn.item = startMessage(sid, s, turn.text);
      reply(id, {});
      return;
    case "permission": {
      turn.request = nextId(s, "req");
      emit(sid, {
        type: "request_opened",
        request: {
          id: turn.request,
          liveness: "live",
          kind: "permission",
          permission: {
            title: "Run `true`",
            options: [
              { id: "allow", label: "Allow", kind: "allow_once" },
              { id: "deny", label: "Deny", kind: "deny" },
            ],
          },
        },
      });
      reply(id, {});
      return;
    }
    case "question": {
      turn.request = nextId(s, "req");
      emit(sid, {
        type: "request_opened",
        request: {
          id: turn.request,
          liveness: "live",
          kind: "question",
          question: {
            questions: [
              {
                id: "q1",
                text: "Which branch?",
                options: [
                  { id: "main", label: "main" },
                  { id: "dev", label: "dev" },
                ],
              },
            ],
          },
        },
      });
      reply(id, {});
      return;
    }
    case "crash":
      turn.text = "about to crash";
      turn.item = startMessage(sid, s, turn.text);
      reply(id, {});
      setTimeout(() => process.exit(3), 20);
      return;
    case "garbage":
      reply(id, {});
      process.stdout.write("this is not json\n");
      return;
    case "huge":
      reply(id, {});
      emit(sid, { type: "item_delta", item_id: "x", channel: "text", text: "x".repeat(2 << 20) });
      return;
    case "fatal":
      reply(id, {});
      emit(sid, { type: "fatal", error: { code: "agent", message: "the harness gave up" } });
      sessions.delete(sid);
      return;
    case "stray":
      emit("no-such-session", { type: "turn_started", turn_id: "stray" });
      break;
    case "unknown":
      emit(sid, { type: "from_a_later_version", detail: { anything: [1, 2, 3] } });
      break;
    default:
      break;
  }
  const text = trigger === "open title" ? (s.title ?? "no title") : "hello";
  const item = startMessage(sid, s, text);
  completeMessage(sid, item, text);
  emit(sid, { type: "turn_completed", turn_id: turn.id, stop_reason: "end_turn" });
  s.turn = null;
  reply(id, {});
  if (trigger === "title") emit(sid, { type: "session_title", title: "Fixture title" });
  if (trigger === "title usage") {
    emit(sid, {
      type: "session_title",
      title: "Fixture title",
      usage: { tokens: { input: 40, output: 6 } },
    });
  }
}

function session(id, p) {
  const s = sessions.get(p?.session_id);
  if (s === undefined) fail(id, "not_found", `no session ${p?.session_id}`);
  return s;
}

function handle(msg) {
  const { id, method, params: p } = msg;
  if (id === undefined) return; // no notifications from the host in v1
  switch (method) {
    case "driver/initialize":
      return reply(id, {
        protocol: PROTOCOL,
        driver: { kind: "ext", name: "Fixture", version: "1.0.0" },
      });
    case "driver/probe":
      if (flag("probe-cwd")) {
        return reply(id, {
          installed: true,
          version: process.cwd(),
          authenticated: true,
          message: `cwd: ${p.cwd ?? "none"}`,
        });
      }
      return reply(id, { installed: true, version: "1.0.0-fixture", authenticated: true });
    case "driver/shutdown":
      for (const [sid, s] of sessions) endTurn(sid, s, "interrupted");
      sessions.clear();
      reply(id, {});
      if (!flag("ignore-shutdown")) setImmediate(() => process.exit(0));
      return;
    case "session/open": {
      if (p.resume !== undefined && p.resume !== null && !String(p.resume).startsWith("fx-")) {
        return fail(id, "invalid_params", "not a fixture resume token");
      }
      const s = {
        turn: null,
        counter: 0,
        config: p.config ?? {},
        settings: p.agent_settings ?? {},
        title: p.title,
      };
      sessions.set(p.session_id, s);
      const token = `fx-${p.session_id}`;
      if (s.settings.fixture?.ready !== false) {
        emit(p.session_id, {
          type: "ready",
          resume_token: token,
          config: configOf(s),
          capabilities: capsOf(s),
        });
      }
      const result = { capabilities: capsOf(s), config: configOf(s), resume_token: token };
      const delay = Number(s.settings.fixture?.open_delay_ms ?? 0);
      if (delay > 0) return setTimeout(() => reply(id, result), delay);
      return reply(id, result);
    }
    case "turn/start": {
      const s = session(id, p);
      if (s === undefined) return;
      if (s.turn !== null) return fail(id, "invalid_state", "a turn is running");
      if (p.input.some((b) => b.type === "image"))
        return fail(id, "unsupported", "images", "images");
      return startTurn(id, p.session_id, s, p.input);
    }
    case "turn/steer": {
      const s = session(id, p);
      if (s === undefined) return;
      if (s.turn === null) return fail(id, "invalid_state", "no turn is running");
      if (s.turn.item !== null) {
        s.turn.text += " (steered)";
        emit(p.session_id, {
          type: "item_delta",
          item_id: s.turn.item,
          channel: "text",
          text: " (steered)",
        });
      }
      return reply(id, {});
    }
    case "turn/interrupt": {
      const s = session(id, p);
      if (s === undefined) return;
      endTurn(p.session_id, s, "interrupted");
      return reply(id, {});
    }
    case "request/resolve": {
      const s = session(id, p);
      if (s === undefined) return;
      if (s.turn === null || s.turn.request !== p.request_id) {
        return fail(id, "not_found", `no open request ${p.request_id}`);
      }
      s.turn.request = null;
      const r = p.resolution;
      const text = r.type === "option" ? `chose ${r.option_id}` : r.type;
      const item = startMessage(p.session_id, s, text);
      completeMessage(p.session_id, item, text);
      emit(p.session_id, { type: "turn_completed", turn_id: s.turn.id, stop_reason: "end_turn" });
      s.turn = null;
      return reply(id, {});
    }
    case "session/set_config": {
      const s = session(id, p);
      if (s === undefined) return;
      if (p.key === "permission_mode") {
        if (!CAPABILITIES.permission_modes.includes(p.value)) {
          return fail(id, "unsupported", "permission_mode", "permission_mode");
        }
        s.config.permission_mode = p.value;
        return reply(id, { effect: "immediate" });
      }
      if (p.key === "model") {
        if (p.value !== "fast" && p.value !== "slow") {
          return fail(id, "invalid_params", `unknown model ${p.value}`);
        }
        s.config.model = p.value;
        return reply(id, { effect: "next_turn" });
      }
      return fail(id, "unsupported", "config", "config");
    }
    case "session/fork":
      return fail(id, "unsupported", "fork", "fork");
    case "session/rewind":
      return fail(id, "unsupported", "rewind", "rewind");
    case "session/close": {
      const s = sessions.get(p?.session_id);
      if (s !== undefined) {
        endTurn(p.session_id, s, "interrupted");
        sessions.delete(p.session_id);
      }
      return reply(id, {});
    }
    default:
      return write({
        jsonrpc: "2.0",
        id,
        error: { code: -32601, message: `method not found: ${method}` },
      });
  }
}

const rl = createInterface({ input: process.stdin, crlfDelay: Number.POSITIVE_INFINITY });
rl.on("line", (line) => {
  if (hung || line.trim() === "") return;
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  handle(msg);
});
rl.on("close", () => process.exit(0));
