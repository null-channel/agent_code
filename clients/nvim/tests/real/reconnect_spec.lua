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

h.test("a turn that ends while the connection is down is reviewed when it arrives", function(env)
  local ac = h.setup(env)
  local client = require("agentcode.client")
  local api = vim.api
  local s = h.new_session()
  local other = h.spawn_nvim(env)
  h.remote(other, "require('agentcode').open_session(...)", s.id)
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return s ~= nil and s.state.sync == 'synced'",
    "the other editor to load the session"
  )
  local seen = {}
  local group = api.nvim_create_augroup("agentcode.test.caughtup", { clear = true })
  for _, name in ipairs({ "AgentCodeTurnCompleted", "AgentCodeFilesChanged" }) do
    api.nvim_create_autocmd("User", {
      group = group,
      pattern = name,
      callback = function(ev)
        seen[#seen + 1] = { name = name, session_id = ev.data.session_id }
      end,
    })
  end
  ac.ask("script: permission\nchange calc.lua")
  h.wait(function()
    return #s.state:open_requests() == 1
  end, "the request")
  -- The connection drops: the bridge dies.
  local pid = client.rpc and client.rpc.proc and client.rpc.proc.pid
  t.ok(pid ~= nil, "the bridge runs")
  vim.uv.kill(pid, "sigkill")
  h.wait(function()
    return client.state == "stopped"
  end, "the plugin to notice")
  -- Meanwhile the file changes and the other editor approves: the turn ends.
  vim.fn.writefile({ "return {}" }, env.project .. "/calc.lua")
  h.remote(
    other,
    "local s = require('agentcode').current(); s:respond(s.state:open_requests()[1].id, { type = 'option', option_id = 'allow' })"
  )
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return s.state.turns[1].status == 'completed' and s.state.session.status == 'idle'",
    "the turn to end in the other editor"
  )
  t.eq(s.state.turns[1].status, "running", "this editor has not seen it yet")
  -- The next action reconnects; the end of the turn arrives in a replay.
  client.ensure()
  h.wait(function()
    return s.state.turns[1].status == "completed"
  end, "the turn to end here")
  h.wait(function()
    return #seen >= 2
  end, "the User events")
  t.eq(seen, {
    { name = "AgentCodeTurnCompleted", session_id = s.id },
    { name = "AgentCodeFilesChanged", session_id = s.id },
  })
  local qf = vim.fn.getqflist({ items = 0, title = 0 })
  t.contains(qf.title, "Turn 1 changed 1 file")
  t.eq(vim.fn.fnamemodify(api.nvim_buf_get_name(qf.items[1].bufnr), ":t"), "calc.lua")
  api.nvim_del_augroup_by_id(group)
end)
