-- End to end against the real binary: the server dies under a connected
-- plugin; the next action reconnects and the session catches up.

local h = require("real.harness")
local t = require("helpers")

h.test("the server is killed; the next action reconnects and the session catches up", function(env)
  local ac = h.setup(env)
  local client = require("agentcode.client")
  local s = h.new_session()
  ac.ask("script: plain\nbefore the crash")
  h.wait_idle(s)
  local before = s.state.cursor
  local old_pid = h.kill_server(env)
  h.wait(function()
    return client.is_disconnected() or client.state == "stopped"
  end, "the plugin to notice")
  t.ok(
    ac.statusline({ format = "plain" }):find("reconnecting", 1, true)
      or ac.statusline({ format = "plain" }):find("offline", 1, true),
    "the statusline says so: " .. ac.statusline({ format = "plain" })
  )

  -- The next action: a prompt. It reaches a server again (the bridge
  -- starts one) and the session catches up.
  ac.ask("script: plain\nafter the crash")
  h.wait(function()
    return #s.state.turns >= 2 and s.state.turns[2].status == "completed"
  end, "the second turn after the reconnect")
  h.wait_idle(s, 2)
  t.ok(s.state.cursor > before, "the cursor moved on")
  t.eq(s.state.sync, "synced")
  local pid = h.server_pid(env)
  t.ok(pid ~= nil and pid ~= old_pid, "a new server runs")
  local text = h.buffer_text(s)
  t.contains(text, "You said: before the crash")
  t.contains(text, "You said: after the crash")
  t.eq(select(2, text:gsub("## Turn 2", "")), 1, "the second turn is shown once")
end)
