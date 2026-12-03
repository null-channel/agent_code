-- The transport and the session controller against the fixture replayer
-- (crates/ac-fixtures, `ac-fixtures-replay`), which stands in for the bridge.

local t = require("helpers")
local client = require("agentcode.client")
local config = require("agentcode.config")
local rpc = require("agentcode.rpc")
local session_mod = require("agentcode.session")

local uv = vim.uv or vim.loop

local function use_bridge(cmd)
  client._reset()
  config.set({ bridge = { cmd = cmd } })
end

table.insert(t.after_each, function()
  client._reset()
  config.set({})
end)

--- Calls a method and waits for the answer.
local function call(method, params)
  local done, err, result = false, nil, nil
  client.call(method, params, function(e, r)
    done, err, result = true, e, r
  end)
  t.wait_for(function()
    return done
  end, method)
  return err, result
end

--- Creates the fixture session and subscribes to it.
local function open_session(title)
  local err, result =
    call("session/create", { agent_id = "mock", project_id = "prj_0001", title = title })
  t.eq(err, nil, "session/create")
  local s = session_mod.new(result.session.id)
  local done = false
  s:subscribe(nil, function(e)
    t.eq(e, nil, "subscribe")
    done = true
  end)
  t.wait_for(function()
    return done
  end, "subscribe")
  return s
end

local function wait_idle(s, turns)
  t.wait_for(function()
    local st = s.state
    return #st.turns >= turns
      and st.turns[#st.turns].status ~= "running"
      and st.session
      and st.session.status == "idle"
  end, "the turn to end")
end

t.test("rpc: a call times out", function()
  local r = rpc.new({ cmd = { "sleep", "30" }, on_notification = function() end, timeout_ms = 50 })
  t.ok(r:start())
  local got
  r:request("ping", nil, function(err)
    got = err
  end)
  t.wait_for(function()
    return got ~= nil
  end, "the timeout")
  t.eq(got.code, rpc.ERR_TIMEOUT)
  r:stop()
end)

t.test("rpc: a command that cannot start fails cleanly", function()
  local r = rpc.new({ cmd = { "/nonexistent/agentcode-bridge" }, on_notification = function() end })
  local ok, err = r:start()
  t.eq(ok, false)
  t.ok(err ~= nil)
  local got
  r:request("ping", nil, function(e)
    got = e
  end)
  t.wait_for(function()
    return got ~= nil
  end)
  t.eq(got.code, rpc.ERR_CLOSED)
end)

t.test("rpc: stop ends the whole process group", function()
  local child
  local script =
    [[sleep 30 & printf '{"jsonrpc":"2.0","method":"pid","params":{"pid":%d}}\n' $!; wait]]
  local r = rpc.new({
    cmd = { "sh", "-c", script },
    on_notification = function(method, params)
      if method == "pid" then
        child = params.pid
      end
    end,
  })
  t.ok(r:start())
  t.wait_for(function()
    return child ~= nil
  end, "the child's pid")
  t.eq(uv.kill(child, 0), 0, "the grandchild runs")
  r:stop()
  t.wait_for(function()
    local ok = uv.kill(child, 0)
    return ok ~= 0
  end, "the grandchild to stop")
end)

t.test("rpc: lines split across reads and responses out of order", function()
  -- The child answers id 2 before id 1, in pieces.
  local script = [[read a; read b;
printf '{"jsonrpc":"2.0","id":2,"res'; sleep 0.05; printf 'ult":{"n":2}}\n{"jsonrpc":"2.0","method":"note","params":{"x":null}}\n';
printf '{"jsonrpc":"2.0","id":1,"result":{"n":1}}\n'; sleep 5]]
  local notes = {}
  local r = rpc.new({
    cmd = { "sh", "-c", script },
    on_notification = function(method, params)
      notes[#notes + 1] = { method, params }
    end,
  })
  t.ok(r:start())
  local got = {}
  r:request("one", nil, function(err, res)
    got[1] = { err, res }
  end)
  r:request("two", nil, function(err, res)
    got[2] = { err, res }
  end)
  t.wait_for(function()
    return got[1] and got[2]
  end)
  t.eq(got[1][2].n, 1)
  t.eq(got[2][2].n, 2)
  t.eq(#notes, 1)
  t.eq(notes[1][1], "note")
  t.eq(notes[1][2].x, nil, "null decodes to nil")
  r:stop()
end)

t.test("transport: a plain turn over the replayer matches the expected view", function()
  t.capture_notify()
  use_bridge(t.replay_cmd("plain_reply"))
  local s = open_session("Fixture")
  local sent
  s:send("script: plain\nHello", function(err)
    sent = err or true
  end)
  wait_idle(s, 1)
  t.eq(sent, true)
  t.eq(s.state:view(), (t.final_view("plain_reply")))
  t.eq(#t.notified("bridge stopped"), 0)
end)

t.test("transport: a dropped connection resubscribes with the last seq", function()
  t.capture_notify()
  use_bridge(t.replay_cmd("reconnect_replay"))
  local s = open_session("Reconnect")
  s:send("script: slow\nStream slowly")
  wait_idle(s, 1)
  t.eq(client.bridge_state, "connected")
  t.eq(s.state:view(), (t.final_view("reconnect_replay")))
  t.eq(#t.notified("bridge stopped"), 0)
end)

t.test("transport: sync.lost resubscribes and the session goes on", function()
  t.capture_notify()
  use_bridge(t.replay_cmd("slow_consumer"))
  local s = open_session("Slow consumer")
  s:send("script: long\nTell me a story")
  wait_idle(s, 1)
  s:send("script: plain\nagain")
  wait_idle(s, 2)
  t.eq(s.state:view(), (t.final_view("slow_consumer")))
end)

t.test("transport: the bridge dies, is reported once, and restarts on next use", function()
  t.capture_notify()
  use_bridge(t.replay_cmd("reconnect_snapshot", "--cut-at", "disconnect"))
  local s = open_session("Snapshot")
  s:send("script: plain\nfirst")
  wait_idle(s, 1)
  s:send("script: permission\nClean the build directory")
  t.wait_for(function()
    return client.state == "stopped"
  end, "the bridge to die")
  t.eq(#t.notified("bridge stopped"), 1)
  -- The exact number depends on the recorded transcript; what matters is
  -- that the session kept a cursor from before the bridge died.
  local cursor = s.state.cursor
  t.ok(type(cursor) == "number" and cursor > 0, "a cursor from before the bridge died")
  local announced = {}
  s:on("request_opened", function(r)
    announced[#announced + 1] = r.id
  end)

  -- The next use starts a new bridge, which plays the second connection.
  config.set({
    bridge = { cmd = t.replay_cmd(t.write_transcript(t.connection_slice("reconnect_snapshot", 2))) },
  })
  s:resubscribe()
  t.wait_for(function()
    return #s.state:open_requests() == 1
  end, "the snapshot with the open request")
  local req = s.state:open_requests()[1]
  t.eq(announced, { req.id }, "a request that opened while away is announced")
  local answered
  s:respond(req.id, { type = "option", option_id = "allow" }, function(err)
    answered = err or true
  end)
  wait_idle(s, 2)
  t.wait_for(function()
    return answered ~= nil
  end)
  t.eq(answered, true)
  t.eq(s.state:view(), (t.final_view("reconnect_snapshot")))
  t.eq(#t.notified("bridge stopped"), 1, "reported once")
end)

t.test("transport: a partial snapshot pages back with the older key", function()
  t.capture_notify()
  local ac = require("agentcode")
  ac.setup({ bridge = { cmd = t.replay_cmd("paging", "--client", "b") }, flush_ms = 10 })
  local opened
  ac.sessions.open("ses_0001", function(err, s)
    opened = err or s
  end)
  t.wait_for(function()
    return opened ~= nil
  end, "the snapshot")
  local s = opened
  t.eq(s.state.has_older, true)
  local view = require("agentcode.ui.session").get(s)
  vim.api.nvim_set_current_buf(view.buf)
  view:flush()
  t.contains(view:lines(), "… earlier items not loaded")
  local first_turns = #s.state.turns
  vim.api.nvim_feedkeys("gO", "x", false)
  t.wait_for(function()
    return #s.state.turns > first_turns
  end, "the first page")
  vim.api.nvim_feedkeys("gO", "x", false)
  t.wait_for(function()
    return not s.state.has_older
  end, "the second page")
  t.eq(s.state:view(), (t.final_view("paging", "b")))
  view:flush()
  t.eq(table.concat(view:lines(), "\n"):find("earlier items not loaded", 1, true), nil)
  t.contains(view:lines(), "## Turn 1")
  require("agentcode")._reset()
end)

t.test("session: the reply to request/respond may come before or after request.resolved", function()
  local real_call = client.call
  local replies = {}
  client.call = function(_, _, cb)
    replies[#replies + 1] = cb
  end
  local ok, err = pcall(function()
    local open = {
      id = "req_1",
      session_id = "ses_o",
      kind = "permission",
      status = "open",
      permission = {
        title = "x",
        options = { { id = "o1", kind = "allow_once", label = "Allow" } },
      },
    }
    local resolved = vim.tbl_extend("force", vim.deepcopy(open), {
      status = "resolved",
      resolution = { type = "option", option_id = "o1" },
    })
    local function fresh()
      local s = session_mod.new("ses_o")
      s.state:apply_subscribe({
        mode = "snapshot",
        session = { id = "ses_o", status = "waiting", usage = {}, capabilities = {} },
        turns = {},
        items = {},
        in_flight = {},
        requests = { vim.deepcopy(open) },
        last_seq = 1,
        has_older = false,
      })
      return s
    end
    local event = {
      scope = "session",
      session_id = "ses_o",
      seq = 2,
      type = "request.resolved",
      data = { request = resolved },
    }
    -- Reply first, then the event.
    local a = fresh()
    a:respond("req_1", { type = "option", option_id = "o1" })
    replies[#replies](nil, { request = vim.deepcopy(resolved) })
    t.eq(#a.state:open_requests(), 0)
    a:on_event(vim.deepcopy(event))
    -- Event first, then the reply.
    local b = fresh()
    b:respond("req_1", { type = "option", option_id = "o1" })
    b:on_event(vim.deepcopy(event))
    replies[#replies](nil, { request = vim.deepcopy(resolved) })
    t.eq(a.state:view(), b.state:view())
    t.eq(b.state.cursor, 2)
    t.eq(next(a.answering), nil)
    t.eq(next(b.answering), nil)
  end)
  client.call = real_call
  if not ok then
    error(err, 0)
  end
end)

t.test("transport: calls queue while the bridge starts and fail when it cannot", function()
  t.capture_notify()
  use_bridge({ "/nonexistent/agentcode" })
  local got
  client.call("ping", nil, function(err)
    got = err
  end)
  t.wait_for(function()
    return got ~= nil
  end)
  t.eq(got.code, rpc.ERR_SPAWN)
  t.eq(#t.notified("could not start the bridge"), 1)
end)
