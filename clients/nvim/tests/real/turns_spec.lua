-- End to end against the real binary: turns, requests and interrupts, the
-- waiting state, and two editors on one session.

local h = require("real.harness")
local t = require("helpers")

local api = vim.api

local function panel()
  return require("agentcode.ui.panel")
end

h.test("a plain turn streams into the session buffer", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  t.ok(panel().is_open(), "the panel opens")
  local events = {}
  local group = api.nvim_create_augroup("agentcode.test.events", { clear = true })
  for _, name in ipairs({ "AgentCodeTurnStarted", "AgentCodeTurnCompleted" }) do
    api.nvim_create_autocmd("User", {
      group = group,
      pattern = name,
      callback = function(ev)
        events[#events + 1] = { name = name, session_id = ev.data.session_id }
      end,
    })
  end
  ac.ask("script: plain\nHello from Neovim")
  h.wait_idle(s)
  local text = h.buffer_text(s)
  t.contains(text, "### You")
  t.contains(text, "Hello from Neovim")
  t.contains(text, "You said: Hello from Neovim")
  t.eq(s.state.turns[1].status, "completed")
  t.eq(#s.state.turns[1].checkpoint.before > 0, true, "a git project gets checkpoints")
  t.eq(events, {
    { name = "AgentCodeTurnStarted", session_id = s.id },
    { name = "AgentCodeTurnCompleted", session_id = s.id },
  })
  t.contains(ac.statusline({ format = "plain" }), "mock · mock-small · idle")
  api.nvim_del_augroup_by_id(group)
end)

h.test("a permission is answered by key and the session shows waiting meanwhile", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  local opened = {}
  local group = api.nvim_create_augroup("agentcode.test.req", { clear = true })
  api.nvim_create_autocmd("User", {
    group = group,
    pattern = "AgentCodeRequestOpened",
    callback = function(ev)
      opened[#opened + 1] = ev.data.request.id
    end,
  })
  ac.ask("script: permission\nClean the build directory")
  h.wait(function()
    return #s.state:open_requests() == 1 and s.state.session.status == "waiting"
  end, "the request and the waiting status")
  -- Waiting, not running, everywhere the state shows.
  t.contains(ac.statusline({ format = "plain" }), "waiting (1 request)")
  local text = h.buffer_text(s)
  t.contains(text, "## Turn 1 · waiting for you")
  t.contains(text, "⚑ Permission: Run `rm -rf build`")
  t.eq(text:find("· working", 1, true), nil, "nothing says working")
  t.eq(opened, { s.state:open_requests()[1].id })

  api.nvim_set_current_win(panel().session_win)
  api.nvim_feedkeys("a", "x", false)
  h.wait_idle(s)
  text = h.buffer_text(s)
  t.contains(text, "⚑ Run `rm -rf build` — Allow once by agentcode.nvim")
  t.contains(text, "Done: removed `build/`.")
  t.contains(text, "## Turn 1\n")
  api.nvim_del_augroup_by_id(group)
end)

h.test("a question is answered", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  ac.ask("script: question\nSet up the release")
  h.wait(function()
    return #s.state:open_requests() == 1
  end, "the question")
  vim.ui.select = function(items, _, on_choice)
    on_choice(items[1])
  end
  vim.ui.input = function(_, on_confirm)
    on_confirm("Run the tests first")
  end
  t.contains(h.buffer_text(s), "Branch: Which branch should I use?")
  api.nvim_set_current_win(panel().session_win)
  api.nvim_feedkeys("r", "x", false)
  h.wait_idle(s)
  local req = s.state.requests[1]
  t.eq(req.status, "resolved")
  t.eq(req.resolution.type, "answers")
  t.contains(h.buffer_text(s), "Run the tests first")
end)

h.test("an interrupt stops the running turn", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  ac.ask("script: interrupt\nWait")
  h.wait(function()
    local turn = s.state:running_turn()
    if not turn then
      return false
    end
    for _, item in ipairs(s.state:turn_items(turn.id)) do
      if item.kind == "tool_call" and item.status == "in_progress" then
        return true
      end
    end
    return false
  end, "the running command")
  vim.cmd("AgentCode stop")
  h.wait_idle(s)
  t.eq(s.state.turns[1].status, "interrupted")
  t.contains(h.buffer_text(s), "## Turn 1 · interrupted")
end)

h.test("two editors on one session: an approval in one resolves it in the other", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  local other = h.spawn_nvim(env)
  h.remote(other, "require('agentcode').open_session(...)", s.id)
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return s ~= nil and s.state.sync == 'synced'",
    "the other editor to load the session"
  )
  ac.ask("script: permission\nClean the build directory")
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return #s.state:open_requests() == 1",
    "the request in the other editor"
  )
  h.wait(function()
    return #s.state:open_requests() == 1
  end, "the request here")
  -- Answer in the other editor, by key in its session buffer.
  h.remote(
    other,
    [[
    local panel = require('agentcode.ui.panel')
    vim.api.nvim_set_current_win(panel.session_win)
    require('agentcode.ui.session').get(require('agentcode').current()):flush()
    vim.api.nvim_feedkeys("a", "x", false)
  ]]
  )
  h.wait_idle(s)
  t.eq(s.state.requests[1].status, "resolved")
  t.eq(s.state.requests[1].resolution, { type = "option", option_id = "allow" })
  t.contains(h.buffer_text(s), "Allow once by agentcode.nvim")
  t.eq(#s.state:open_requests(), 0)
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return s.state.session.status == 'idle'",
    "the other editor to see the end of the turn"
  )
end)
